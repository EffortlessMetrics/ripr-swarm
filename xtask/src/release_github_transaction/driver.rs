//! Drives the decision core through a transport to completion or a stop (ripr#1644).
//!
//! Every step is decided from a fresh read. A step is performed at most once
//! per run: if a fresh read still proposes it, the write was not observed and
//! the run stops instead of writing again. A failed write is never retried.

use super::inventory::RemoteInventory;
use super::model::GitHubReleaseTransactionRequest;
use super::plan::{Decision, Planned, ProvenancePolicy, Step, VerifiedAuthorization, decide_under};
use serde::Serialize;

pub(crate) const RECEIPT_SCHEMA: &str = "ripr.release.github_transaction.receipt.v1";

pub(crate) trait Transport {
    /// One fresh read. A failed read is reported inside the inventory as
    /// unavailable, never as absent.
    fn observe(&mut self, request: &GitHubReleaseTransactionRequest) -> RemoteInventory;
    /// Revalidate authority, custody and remote state and durably reserve the
    /// exact intent before dispatch. A refusal attempted no remote write.
    fn prepare(
        &mut self,
        _request: &GitHubReleaseTransactionRequest,
        _authorization: &VerifiedAuthorization,
        _step: &Step,
    ) -> Result<(), String> {
        Ok(())
    }
    /// Perform exactly one mutation. `Err` means its outcome is unknown.
    fn perform(
        &mut self,
        request: &GitHubReleaseTransactionRequest,
        authorization: &VerifiedAuthorization,
        step: &Step,
    ) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    /// A fresh read shows every object public and exact.
    Complete,
    /// The decision core stopped; see `last.decision`.
    Stopped,
    /// Fresh pre-dispatch validation refused; this step was not submitted.
    RefusedBeforeWrite,
    /// A write reported failure. What it changed is in `last`, read afterwards.
    WriteOutcomeUnknown,
    /// A write reported success but a fresh read still proposes the same step.
    StepNotObserved,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct Receipt {
    pub(crate) schema: &'static str,
    pub(crate) outcome: Outcome,
    pub(crate) detail: String,
    /// Every step this run attempted, in order, whatever its outcome.
    pub(crate) performed: Vec<Step>,
    /// The decision on the last fresh read, with its classification.
    pub(crate) last: Planned,
}

pub(crate) fn run(
    request: &GitHubReleaseTransactionRequest,
    authorization: &VerifiedAuthorization,
    transport: &mut dyn Transport,
) -> Receipt {
    run_under(
        request,
        authorization,
        ProvenancePolicy::Required,
        transport,
    )
}

pub(crate) fn run_under(
    request: &GitHubReleaseTransactionRequest,
    authorization: &VerifiedAuthorization,
    provenance: ProvenancePolicy,
    transport: &mut dyn Transport,
) -> Receipt {
    let decide =
        |inventory: &RemoteInventory| decide_under(request, authorization, inventory, provenance);
    let receipt = |outcome, detail: String, performed, last| Receipt {
        schema: RECEIPT_SCHEMA,
        outcome,
        detail,
        performed,
        last,
    };
    // A draft, one upload per subject and a finalization. The tag is pre-existing.
    let most_steps = request.subjects.len() + 2;
    let mut performed: Vec<Step> = Vec::new();
    loop {
        let planned = decide(&transport.observe(request));
        let step = match &planned.decision {
            Decision::Stop { stop } => {
                let detail = stop.detail.clone();
                return receipt(Outcome::Stopped, detail, performed, planned);
            }
            Decision::Proceed {
                step: Step::Complete,
            } => return receipt(Outcome::Complete, String::new(), performed, planned),
            Decision::Proceed { step } => step.clone(),
        };
        if performed.contains(&step) || performed.len() >= most_steps {
            let detail = "a write reported success but a fresh read does not show it".to_string();
            return receipt(Outcome::StepNotObserved, detail, performed, planned);
        }
        if let Err(error) = transport.prepare(request, authorization, &step) {
            return receipt(Outcome::RefusedBeforeWrite, error, performed, planned);
        }
        performed.push(step.clone());
        if let Err(error) = transport.perform(request, authorization, &step) {
            let after = decide(&transport.observe(request));
            return receipt(Outcome::WriteOutcomeUnknown, error, performed, after);
        }
    }
}
