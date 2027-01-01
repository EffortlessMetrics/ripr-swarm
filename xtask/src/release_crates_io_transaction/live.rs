//! The live crates.io transaction (ripr#1649).
//!
//! Each step is decided by the existing decision core from a fresh registry
//! read. The transport keeps a durable per-package attempt record keyed by
//! authorization and transaction request, records each attempt before its
//! upload starts, and uploads only the exact captured payload. A failed
//! upload ends the run and is never retried. A rerun whose runner no longer
//! holds the attempt record can only verify a finished set, never upload. The
//! only entry takes the release authority's started-execution capability; a
//! deserialized authorization cannot reach an upload.

mod journal;
mod upload;

pub(crate) use upload::{CurlPut, Upload};

use super::custody::CapturedPackages;
use super::driver::{self, Outcome, Transport};
use super::observe::{self, RegistryRead};
use super::plan::{CratesIoTransactionRequest, RegistryInventory, RegistryObservation};
use crate::release_authority::StartedCratesIoExecution;
use journal::AttemptJournal;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

pub(crate) const LIVE_RECEIPT_SCHEMA: &str = "ripr.release.crates_io_transaction.live_receipt.v1";

/// How long a reported upload is given to become readable before the next
/// decision. A package still unreadable after this stops the run as
/// unavailable; it is never uploaded again.
#[derive(Clone, Copy)]
pub(crate) struct Settle {
    pub(crate) reads: u32,
    pub(crate) pause: Duration,
}

pub(crate) const SETTLE: Settle = Settle {
    reads: 30,
    pause: Duration::from_secs(10),
};

#[derive(Debug, Serialize)]
struct UploadRecord {
    package: String,
    payload_sha256: String,
    /// `None` when the registry answered HTTP 200.
    failure: Option<String>,
}

struct LiveTransport<'a> {
    reader: &'a mut dyn RegistryRead,
    uploader: &'a mut dyn Upload,
    /// `None` on a rerun without its attempt record: every package then counts
    /// as attempted, so the decision core can verify but never propose one.
    journal: Option<AttemptJournal>,
    captured: &'a CapturedPackages,
    settle: Settle,
    uploads: Vec<UploadRecord>,
}

impl Transport for LiveTransport<'_> {
    fn observe(&mut self, request: &CratesIoTransactionRequest) -> RegistryInventory {
        let mut inventory = observe::observe(self.reader, request);
        inventory.attempted = match &self.journal {
            Some(journal) => journal.attempted().clone(),
            None => request
                .packages
                .iter()
                .map(|package| package.name.clone())
                .collect(),
        };
        inventory
    }

    fn publish(&mut self, request: &CratesIoTransactionRequest, name: &str) -> Result<(), String> {
        let package = self.captured.get(name)?;
        let node = request
            .packages
            .iter()
            .find(|node| node.name == name)
            .ok_or("the package is outside the request")?;
        let payload_sha256 = package.custody.payload_sha256.clone();
        // Nothing is sent unless the attempt is durably recorded first.
        let journal = self
            .journal
            .as_mut()
            .ok_or("this run holds no attempt record; nothing was uploaded")?;
        journal
            .record_intent(name, &payload_sha256)
            .map_err(|error| format!("{error}; nothing was uploaded"))?;
        let reported = self.uploader.put(package.payload());
        let retained = journal.record_report(name, reported.is_ok());
        self.uploads.push(UploadRecord {
            package: name.to_string(),
            payload_sha256,
            failure: reported.as_ref().err().cloned(),
        });
        reported?;
        retained?;
        // Registry API and index propagate separately. Wait for both before
        // the next decision so a dependent is never proposed against a
        // dependency the index cannot resolve yet.
        for read in 0..self.settle.reads {
            if let RegistryObservation::Present {
                downloaded_sha256: Some(_),
                ..
            } = observe::observe_package(self.reader, node)
            {
                break;
            }
            if read + 1 < self.settle.reads {
                std::thread::sleep(self.settle.pause);
            }
        }
        Ok(())
    }
}

/// Run the transaction under one started execution. `archives` maps each
/// package name to the exact retained `.crate` bytes. A started
/// transaction returns its receipt whatever the outcome. `Err` means it never
/// started, or a verify-only rerun found the package set incomplete.
pub(crate) fn execute(
    execution: &StartedCratesIoExecution,
    request: &CratesIoTransactionRequest,
    archives: &BTreeMap<String, Vec<u8>>,
    journal_dir: &Path,
    reader: &mut dyn RegistryRead,
    uploader: &mut dyn Upload,
    settle: Settle,
) -> Result<(Outcome, serde_json::Value), String> {
    let authorization = execution.authorization();
    let request_id = request.request_id()?;
    if authorization.transaction_request_id != request_id {
        return Err("the started execution authorizes another transaction request".into());
    }
    // Byte identity, Cargo VCS identity and the wire frame are fixed here,
    // before the record exists or any credentialed step.
    let captured = CapturedPackages::from_bytes(request, archives)?;
    let journal = AttemptJournal::open(
        journal_dir,
        &authorization.authorization_id,
        &request_id,
        execution.run_attempt() == 1,
    )?;
    let verify_only = journal.is_none();
    let journal_path = journal
        .as_ref()
        .map(|journal| journal.path().display().to_string());
    let mut transport = LiveTransport {
        reader,
        uploader,
        journal,
        captured: &captured,
        settle,
        uploads: Vec::new(),
    };
    let receipt = driver::run(request, authorization, &mut transport);
    let outcome = receipt.outcome;
    if verify_only && outcome != Outcome::Complete {
        return Err(format!(
            "a rerun has no attempt record for this authorization, so earlier uploads cannot be established and none may start; the registry does not show the complete exact package set: {}",
            receipt.detail
        ));
    }
    let value = serde_json::json!({
        "schema": LIVE_RECEIPT_SCHEMA,
        "authorization_id": authorization.authorization_id,
        "transaction_request_id": request_id,
        "run_id": execution.run_id(),
        "run_attempt": execution.run_attempt(),
        "execution_start_consumption_id": execution.consumption_id(),
        "attempt_record": {"schema": journal::JOURNAL_SCHEMA, "path": journal_path},
        "uploads": transport.uploads,
        "publication_attempted": !transport.uploads.is_empty(),
        "transaction": receipt,
        "outcome": match outcome {
            Outcome::Complete => "complete",
            Outcome::Stopped => "stopped",
            Outcome::WriteOutcomeUnknown => "write_outcome_unknown",
        },
    });
    Ok((outcome, value))
}

#[cfg(test)]
mod tests;
