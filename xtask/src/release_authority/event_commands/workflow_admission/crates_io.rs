//! The crates.io channel's live entry (ripr#1649).
//!
//! `StartedCratesIoExecution` is the capability the live crates.io transport
//! requires. Its only constructor takes an admitted workflow event whose
//! exact run already has a durable execution start that reports no channel
//! activity, on the reviewed crates.io route. It cannot be deserialized or
//! built from caller data.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::VerifiedWorkflowEvent;
use super::route::PublicationRoute;
use crate::release_authority::publication_inputs::VerifiedShipInputs;
use crate::release_authority::release_authorization_packet::{Channel, Packet, SubjectClass};
use crate::release_crates_io_transaction::{
    CratesIoTransactionRequest, CurlPut, HttpsGet, Outcome, SETTLE, VerifiedAuthorization,
    execute_live,
};
use crate::release_github_transaction::CapturedRetained;

pub(crate) struct StartedCratesIoExecution {
    authorization: VerifiedAuthorization,
    run_id: u64,
    run_attempt: u64,
    consumption_id: String,
}

impl StartedCratesIoExecution {
    pub(crate) fn authorization(&self) -> &VerifiedAuthorization {
        &self.authorization
    }

    pub(crate) fn run_id(&self) -> u64 {
        self.run_id
    }

    pub(crate) fn run_attempt(&self) -> u64 {
        self.run_attempt
    }

    pub(crate) fn consumption_id(&self) -> &str {
        &self.consumption_id
    }
}

pub(super) fn started(
    admitted: &VerifiedWorkflowEvent,
    route: PublicationRoute,
) -> Result<StartedCratesIoExecution, String> {
    if route.channel() != Channel::CratesIo {
        return Err("this publication route does not publish to crates.io".into());
    }
    let start = admitted
        .start
        .as_ref()
        .ok_or("this run has no durable execution start; record it before publishing")?;
    if start.record.run_id != admitted.runner.run_id {
        return Err("the execution start belongs to another run".into());
    }
    if !start.record.before_channel_execution() {
        return Err(
            "the execution start already reports channel activity; reconcile it separately".into(),
        );
    }
    Ok(StartedCratesIoExecution {
        authorization: authorization(admitted.packet()?)?,
        run_id: admitted.runner.run_id,
        run_attempt: admitted.runner.run_attempt,
        consumption_id: start.record.consumption_id.clone(),
    })
}

/// The decision core's view of an authenticated packet.
fn authorization(packet: &Packet) -> Result<VerifiedAuthorization, String> {
    let subjects = packet
        .subjects
        .iter()
        .map(|subject| {
            let sha256 = subject.sha256.strip_prefix("sha256:").unwrap_or_default();
            if subject.class != SubjectClass::Crate || sha256.is_empty() {
                return Err("a crates.io authorization names a subject that is not a crate".into());
            }
            Ok((subject.name.clone(), sha256.to_string()))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(VerifiedAuthorization {
        authorization_id: packet.authorization_id.clone(),
        transaction_request_id: packet.transaction_request_id.clone(),
        allowed_operations: packet
            .allowed
            .iter()
            .map(|operation| operation.as_str().to_string())
            .collect(),
        subjects,
    })
}

/// The exact retained `.crate` bytes for each package, by name. The
/// captured set must be exactly the request's archives.
pub(super) fn archives<'a>(
    request: &CratesIoTransactionRequest,
    members: impl IntoIterator<Item = (&'a str, &'a [u8])>,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut by_file: BTreeMap<&str, &[u8]> = BTreeMap::new();
    for (name, bytes) in members {
        if by_file.insert(name, bytes).is_some() {
            return Err("the retained inputs name one archive twice".into());
        }
    }
    let mut archives = BTreeMap::new();
    for package in &request.packages {
        let file = format!("{}-{}.crate", package.name, package.version);
        let bytes = by_file
            .remove(file.as_str())
            .ok_or("a requested package archive is not among the retained inputs")?;
        archives.insert(package.name.clone(), bytes.to_vec());
    }
    if !by_file.is_empty() {
        return Err("the retained inputs hold a member outside the crates.io request".into());
    }
    Ok(archives)
}

/// `release-authority publish-crates-io` after the shared admission, input
/// capture and route checks. Returns the receipt and whether it completed.
pub(super) fn publish(
    admitted: &mut VerifiedWorkflowEvent,
    route: PublicationRoute,
    inputs: &VerifiedShipInputs,
    captured: &CapturedRetained<'_>,
    request: &[u8],
    git: &super::Git,
) -> Result<(Value, bool), String> {
    let environment = std::env::var("RIPR_RELEASE_ENVIRONMENT")
        .map_err(|_error| "the publication job did not name its environment")?;
    route.check_environment(&environment)?;
    let request: CratesIoTransactionRequest = serde_json::from_slice(request)
        .map_err(|_error| "the authenticated crates.io request cannot be decoded")?;
    inputs.check_request_id(&request.request_id()?)?;
    let members = captured
        .members()
        .map(|(member, bytes)| (member.name(), bytes));
    let archives = archives(&request, members)?;
    let temp = PathBuf::from(
        std::env::var_os("RUNNER_TEMP").ok_or("the runner temp directory is unavailable")?,
    );
    if !temp.is_absolute() || !temp.is_dir() {
        return Err("the runner temp directory is unavailable".into());
    }
    // The credential is read last, after every refusal that needs none.
    admitted.revalidate()?;
    inputs.revalidate(admitted, git)?;
    let execution = started(admitted, route)?;
    let token = std::env::var(route.credential())
        .map_err(|_error| "the publication job did not supply its crates.io credential")?;
    run(
        &execution,
        &request,
        &archives,
        &temp,
        &mut CurlPut::new(token)?,
    )
}

fn run(
    execution: &StartedCratesIoExecution,
    request: &CratesIoTransactionRequest,
    archives: &BTreeMap<String, Vec<u8>>,
    temp: &Path,
    uploader: &mut CurlPut,
) -> Result<(Value, bool), String> {
    let (outcome, receipt) = execute_live(
        execution,
        request,
        archives,
        temp,
        &mut HttpsGet,
        uploader,
        SETTLE,
    )?;
    Ok((receipt, outcome == Outcome::Complete))
}

#[cfg(test)]
impl StartedCratesIoExecution {
    /// Transport tests only: the capability for a fixture authorization.
    /// Its production constructor is covered by the joined admission tests.
    pub(crate) fn for_transport_tests(
        authorization: VerifiedAuthorization,
        run_attempt: u64,
    ) -> Self {
        Self {
            authorization,
            run_id: 202,
            run_attempt,
            consumption_id: "fixture-start".into(),
        }
    }
}
