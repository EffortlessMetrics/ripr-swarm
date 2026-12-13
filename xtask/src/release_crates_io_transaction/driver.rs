//! Drives the decision core through a transport to completion or a stop (ripr#1649).
//!
//! Every upload is decided from a fresh registry read. The transport owns
//! the durable attempt record and reports it with each read, so an upload
//! whose result never appears is not proposed again: the next read stops the
//! run `attempt_consumed`. A failed upload is never retried here.

use super::plan::{
    CratesIoTransactionRequest, Decision, Planned, RegistryInventory, Step, VerifiedAuthorization,
    decide,
};
use serde::Serialize;

pub(crate) const RECEIPT_SCHEMA: &str = "ripr.release.crates_io_transaction.receipt.v1";

pub(crate) trait Transport {
    /// One fresh read of every package, with the attempt record so far.
    fn observe(&mut self, request: &CratesIoTransactionRequest) -> RegistryInventory;
    /// Record the attempt durably, then upload exactly this package. `Err`
    /// means the upload's outcome is unknown.
    fn publish(&mut self, request: &CratesIoTransactionRequest, name: &str) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    /// A fresh read shows every package public with the exact bytes.
    Complete,
    /// The decision core stopped; see `last.decision`.
    Stopped,
    /// An upload reported failure. What the registry shows is in `last`.
    WriteOutcomeUnknown,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct Receipt {
    pub(crate) schema: &'static str,
    pub(crate) outcome: Outcome,
    pub(crate) detail: String,
    /// Every package this run attempted to upload, in order.
    pub(crate) attempted: Vec<String>,
    /// The decision on the last fresh read, with per-package states.
    pub(crate) last: Planned,
}

pub(crate) fn run(
    request: &CratesIoTransactionRequest,
    authorization: &VerifiedAuthorization,
    transport: &mut dyn Transport,
) -> Receipt {
    let receipt = |outcome, detail: String, attempted, last| Receipt {
        schema: RECEIPT_SCHEMA,
        outcome,
        detail,
        attempted,
        last,
    };
    let mut attempted: Vec<String> = Vec::new();
    loop {
        let mut inventory = transport.observe(request);
        // Whatever the transport's record says, this run never uploads a
        // package it has already tried.
        inventory.attempted.extend(attempted.iter().cloned());
        let planned = decide(request, authorization, &inventory);
        let name = match &planned.decision {
            Decision::Stop { stop } => {
                let detail = stop.detail.clone();
                return receipt(Outcome::Stopped, detail, attempted, planned);
            }
            Decision::Proceed {
                step: Step::Complete,
            } => return receipt(Outcome::Complete, String::new(), attempted, planned),
            Decision::Proceed {
                step: Step::Publish { name },
            } => name.clone(),
        };
        attempted.push(name.clone());
        if let Err(error) = transport.publish(request, &name) {
            let mut after = transport.observe(request);
            after.attempted.extend(attempted.iter().cloned());
            let last = decide(request, authorization, &after);
            return receipt(Outcome::WriteOutcomeUnknown, error, attempted, last);
        }
    }
}
