//! Live runner admission for the source release controller (ripr#1646).
//!
//! The only production constructor reads the delivered event and independently
//! checks the exact running Actions attempt. A rendered receipt is diagnostic
//! evidence; it cannot be deserialized back into this capability. Verification
//! commands are read-only. Explicit execution-start recording uses the same
//! admission and performs no publication.

use std::path::{Path, PathBuf};

use super::super::github_reader::CommentObservation;
use super::super::release_authorization_consumption::{ConsumptionRecord, State};
use super::super::release_authorization_event::{EventReceipt, with_receipt_id};
use super::super::release_authorization_packet::Channel;
use super::super::workflow_observation::RunnerFacts;
use super::{
    Authority, AuthorizerPolicy, DEFAULT_OUT, Durable, EventFacts, Flags, Git, LiveReader, Outcome,
    POLICY_PATH, Packet, RecordInputs, TagRead, decide_event, finish, observe_durable,
};

mod bootstrap;
mod crates_io;
mod github_publish;
mod journal;
mod probe;
mod route;

pub(crate) use crates_io::StartedCratesIoExecution;

pub(super) fn bootstrap_workflow(args: &[String]) -> Result<(), String> {
    bootstrap::run(args)
}

pub(super) fn render_workflow_input_locator(args: &[String]) -> Result<(), String> {
    bootstrap::render(args)
}

const WORKFLOW_FLAGS: [&str; 7] = [
    "--repository",
    "--issue",
    "--comment",
    "--expected-body-sha256",
    "--bindings",
    "--remote",
    "--out",
];
const WORKFLOW_RECEIPT: &str = "workflow-event-receipt.json";
const SHIP_INPUTS_RECEIPT: &str = "ship-inputs-receipt.json";
const RETAINED_INPUTS_RECEIPT: &str = "retained-inputs-receipt.json";
const PUBLICATION_ROUTE_RECEIPT: &str = "publication-route-receipt.json";

/// A live verified event, never caller-supplied authority JSON.
pub(in crate::release_authority) struct VerifiedWorkflowEvent {
    inputs: RecordInputs,
    remote: String,
    runner: RunnerFacts,
    triggering_actor: u64,
    facts: EventFacts,
    durable: Durable,
    receipt: EventReceipt,
    start: Option<ExecutionStart>,
}

#[derive(Debug, PartialEq, Eq)]
struct ExecutionStart {
    comment: CommentObservation,
    record: ConsumptionRecord,
}

/// Private observation seam. The production constructor below obtains every
/// field from the actual runner, live API, existing record owner and Git.
/// Tests may substitute those I/O observations; there is no fixture CLI or
/// exported constructor that can turn caller data into live authority.
struct WorkflowObservation {
    runner: RunnerFacts,
    triggering_actor: u64,
    durable: Durable,
    facts: EventFacts,
    checkout_head: Option<String>,
    source_tree: Option<String>,
    checkout_clean: bool,
}

impl VerifiedWorkflowEvent {
    fn observe(inputs: RecordInputs, remote: String) -> Result<Self, String> {
        let runner = RunnerFacts::read()?;
        let reader = LiveReader::new();
        let triggering_actor = runner.live_attempt(&reader)?;
        let git = Git::new(Path::new("."));
        let durable = live_durable(&inputs, &remote, &reader, &git)?;
        let packet = durable.packet().ok_or_else(|| {
            format!(
                "workflow record is not a live authorization: {}",
                durable.receipt.reasons.join("; ")
            )
        })?;
        let checkout_head = git.head()?;
        let source_tree = git.tree_of(&packet.source_commit)?;
        let checkout_clean = git.worktree_clean()?;
        let tag = match packet.event_ref.as_deref() {
            Some(full_ref) => git.read_tag(full_ref),
            None => TagRead::Missing,
        };
        let peeled_tree = match &tag {
            TagRead::Annotated(tag) => git.tree_of(&tag.object),
            _ => Ok(None),
        };
        let facts = EventFacts {
            event_name: runner.event_name.clone(),
            payload: Ok(runner.payload.clone()),
            actor_id: Ok(runner.actor_id),
            workflow_commit: runner.workflow_commit.clone(),
            workflow_blob: git.blob_at(&runner.workflow_commit, &packet.workflow_path),
            policy_pinned: git
                .file_at(&packet.workflow_commit, POLICY_PATH)
                .map(|bytes| bytes.as_deref() == Some(durable.policy_text.as_bytes())),
            tag,
            peeled_tree,
            request: runner.request.clone(),
        };
        Self::from_observation(
            inputs,
            remote,
            WorkflowObservation {
                runner,
                triggering_actor,
                durable,
                facts,
                checkout_head,
                source_tree,
                checkout_clean,
            },
        )
    }

    fn from_observation(
        inputs: RecordInputs,
        remote: String,
        observed: WorkflowObservation,
    ) -> Result<Self, String> {
        let WorkflowObservation {
            runner,
            triggering_actor,
            durable,
            facts,
            checkout_head,
            source_tree,
            checkout_clean,
        } = observed;
        let packet = durable
            .packet()
            .ok_or("workflow record is not a live authorization")?;
        bind_runtime(packet, &runner, triggering_actor)?;
        if facts.event_name != runner.event_name
            || facts.payload.as_ref() != Ok(&runner.payload)
            || facts.actor_id != Ok(runner.actor_id)
            || facts.workflow_commit != runner.workflow_commit
            || facts.request != runner.request
        {
            return Err("event observations differ from the actual runner facts".into());
        }
        let envelope = durable
            .envelope
            .as_ref()
            .ok_or("no event envelope was derived")?;
        let index = durable
            .consumption_index
            .as_ref()
            .map_err(|error| format!("execution start index: {}: {}", error.kind, error.detail))?;
        let start = owned_start(
            index,
            &durable.policy,
            packet,
            &envelope.id,
            durable.expected_tag_object.as_deref(),
            runner.run_id,
        )?;
        if runner.run_attempt > 1 && start.is_none() {
            return Err("a rerun has no retained execution start to resume".to_string());
        }
        if checkout_head.as_deref() != Some(packet.workflow_commit.as_str())
            || source_tree.as_deref() != Some(packet.source_tree.as_str())
            || !checkout_clean
        {
            return Err(
                "workflow checkout or candidate tree differs from the authorization".into(),
            );
        }
        let receipt = decide_event(
            &facts,
            &Authority {
                packet: Some(packet),
                record_receipt_id: durable.receipt.receipt_id(),
                record_disposition: durable.receipt.disposition.as_str(),
                record_admits: durable.receipt.admits(),
                envelope: durable.envelope.as_ref(),
                envelope_refusal: durable.envelope_refusal.as_deref(),
                expected_tag_object: durable.expected_tag_object.as_deref(),
                consumption: &durable.consumption,
                pre_event: None,
            },
        );
        if receipt.outcome != Outcome::Admitted {
            return Err(format!(
                "workflow event is not admitted: {}",
                receipt.value["reasons"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(serde_json::Value::as_str)
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
        }
        Ok(Self {
            inputs,
            remote,
            runner,
            triggering_actor,
            facts,
            durable,
            receipt,
            start,
        })
    }

    /// Re-read record validity, expiry/revocation, event bytes, actual attempt
    /// and pinned workflow. The existing event owner intentionally admits a
    /// non-probe ExecutionStarted resume; the durable-start join must also
    /// check exact run ownership before it exposes a channel capability.
    fn revalidate(&mut self) -> Result<(), String> {
        let fresh = Self::observe(self.inputs.clone(), self.remote.clone())?;
        self.accept_revalidation(fresh)
    }

    fn accept_revalidation(&mut self, fresh: Self) -> Result<(), String> {
        if !self.same_admission(&fresh) || fresh.start != self.start {
            return Err("workflow admission changed during revalidation".to_string());
        }
        *self = fresh;
        Ok(())
    }

    fn same_admission(&self, fresh: &Self) -> bool {
        fresh.runner == self.runner
            && fresh.triggering_actor == self.triggering_actor
            && fresh.facts == self.facts
            && fresh.durable.packet() == self.durable.packet()
            && fresh.durable.expected_tag_object == self.durable.expected_tag_object
    }

    pub(in crate::release_authority) fn packet(&self) -> Result<&Packet, String> {
        self.durable
            .packet()
            .ok_or_else(|| "no live workflow authorization".into())
    }
}

/// The live record, tag and complete comment index of one authorization.
fn live_durable(
    inputs: &RecordInputs,
    remote: &str,
    reader: &LiveReader,
    git: &Git,
) -> Result<Durable, String> {
    let policy_text = std::fs::read_to_string(POLICY_PATH)
        .map_err(|error| format!("read {POLICY_PATH}: {error}"))?;
    let policy = AuthorizerPolicy::parse(&policy_text)?;
    observe_durable(inputs, git, remote, reader, policy, policy_text)
}

/// Reuse the consumption owner for record authenticity and schema. A valid
/// Started record from another run cannot be borrowed; one exact current run
/// may resume. The later write join retains this exact comment/body identity.
fn owned_start(
    index: &[CommentObservation],
    policy: &AuthorizerPolicy,
    packet: &Packet,
    envelope_id: &str,
    tag_object: Option<&str>,
    run_id: u64,
) -> Result<Option<ExecutionStart>, String> {
    let mut start = None;
    for comment in index {
        let record = match ConsumptionRecord::checked_comment(policy, packet, comment) {
            Ok(Some(record)) => record,
            Ok(None) => continue,
            Err(error) => {
                if comment.body.contains(&packet.authorization_id)
                    && ConsumptionRecord::check_writer_account(policy, packet, comment).is_ok()
                {
                    return Err(format!(
                        "owned consumption record {} is invalid: {error}",
                        comment.id
                    ));
                }
                continue;
            }
        };
        if record.state != State::ExecutionStarted {
            continue;
        }
        if !record.belongs_to_start(envelope_id, run_id, tag_object) {
            return Err("execution start belongs to another event, tag or run".to_string());
        }
        if start.is_some() {
            return Err("execution start is ambiguous in the complete comment index".to_string());
        }
        start = Some(ExecutionStart {
            comment: comment.clone(),
            record,
        });
    }
    Ok(start)
}

fn bind_runtime(
    packet: &Packet,
    runner: &RunnerFacts,
    triggering_actor: u64,
) -> Result<(), String> {
    if runner.repository_id != packet.repository_id
        || runner.repository != packet.repository_name
        || runner.workflow_path != packet.workflow_path
    {
        return Err("runner repository or workflow path is not the authorized one".into());
    }
    // Triggering actor is an account id. It never matches an App id merely
    // because the numbers happen to be equal. The original actor is checked
    // separately against the delivered sender by the existing event owner.
    if !packet
        .executors
        .iter()
        .any(|(kind, id)| kind == "user" && *id == triggering_actor)
    {
        return Err("this attempt's triggering account is not an authorized executor".into());
    }
    Ok(())
}

pub(super) fn verify_workflow(args: &[String]) -> Result<(), String> {
    let flags = Flags::parse(args, &WORKFLOW_FLAGS)?;
    let out = PathBuf::from(flags.get("--out").unwrap_or(DEFAULT_OUT));
    with_current_receipt(&out, WORKFLOW_RECEIPT, || observe_workflow(&flags, &out))
}

/// A failed observation must not leave an earlier admitted result at the
/// current invocation's named output. Failure to invalidate that file also
/// refuses observation; sibling reports and directories are never removed.
fn with_current_receipt(
    out: &Path,
    name: &str,
    observe: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let receipt = out.join(name);
    match std::fs::remove_file(&receipt) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "invalidate previous workflow receipt {}: {error}",
                receipt.display()
            ));
        }
    }
    observe()
}

fn verified_from_flags(flags: &Flags<'_>) -> Result<VerifiedWorkflowEvent, String> {
    let policy_text = std::fs::read_to_string(POLICY_PATH)
        .map_err(|error| format!("read {POLICY_PATH}: {error}"))?;
    let policy = AuthorizerPolicy::parse(&policy_text)?;
    let inputs = RecordInputs::read(flags, &policy)?;
    VerifiedWorkflowEvent::observe(inputs, flags.required("--remote")?.to_string())
}

fn observe_workflow(flags: &Flags<'_>, out: &Path) -> Result<(), String> {
    let mut verified = verified_from_flags(flags)?;
    verified.revalidate()?;
    println!(
        "live workflow: repository={} run={} attempt={} workflow={} commit={}",
        verified.runner.repository,
        verified.runner.run_id,
        verified.runner.run_attempt,
        verified.runner.workflow_path,
        verified.runner.workflow_commit
    );
    println!("Read-only event verification; no execution start or publication was performed.");
    finish(
        out,
        WORKFLOW_RECEIPT,
        &verified.receipt.value,
        verified.receipt.outcome,
        verified.durable.receipt.live,
        false,
    )
}

pub(super) fn verify_probe(args: &[String]) -> Result<(), String> {
    probe::verify(args)
}

pub(super) fn render_probe_consumed(args: &[String]) -> Result<(), String> {
    probe::render_consumed(args)
}

pub(super) fn verify_ship_inputs(args: &[String]) -> Result<(), String> {
    run_with_inputs(args, InputAction::Metadata)
}

pub(super) fn verify_retained_inputs(args: &[String]) -> Result<(), String> {
    run_with_inputs(args, InputAction::RetainedBytes)
}

pub(super) fn verify_publication_route(args: &[String]) -> Result<(), String> {
    run_with_inputs(args, InputAction::PublicationRoute)
}

pub(super) fn record_publication_start(args: &[String]) -> Result<(), String> {
    run_with_inputs(args, InputAction::RecordStart)
}

pub(super) fn publish_github(args: &[String]) -> Result<(), String> {
    run_with_inputs(args, InputAction::PublishGithub)
}

pub(super) fn publish_crates_io(args: &[String]) -> Result<(), String> {
    run_with_inputs(args, InputAction::PublishCratesIo)
}

enum InputAction {
    Metadata,
    RetainedBytes,
    PublicationRoute,
    RecordStart,
    PublishGithub,
    PublishCratesIo,
}

fn run_with_inputs(args: &[String], action: InputAction) -> Result<(), String> {
    let mut known = WORKFLOW_FLAGS.to_vec();
    known.extend([
        "--ship-packet",
        "--retained-catalog",
        "--transaction-request",
    ]);
    let flags = Flags::parse(args, &known)?;
    let out = PathBuf::from(flags.get("--out").unwrap_or(DEFAULT_OUT));
    let receipt_name = match action {
        InputAction::Metadata => SHIP_INPUTS_RECEIPT,
        InputAction::RetainedBytes => RETAINED_INPUTS_RECEIPT,
        InputAction::PublicationRoute => PUBLICATION_ROUTE_RECEIPT,
        InputAction::RecordStart => "publication-start-receipt.json",
        InputAction::PublishGithub => github_publish::RECEIPT,
        InputAction::PublishCratesIo => "crates-io-publication-receipt.json",
    };
    if matches!(
        action,
        InputAction::PublishGithub | InputAction::PublishCratesIo
    ) {
        // A refused or incomplete writer must not leave an earlier completion.
        with_current_receipt(&out, journal::COMPLETION_RECEIPT, || Ok(()))?;
    }
    with_current_receipt(&out, receipt_name, || {
        use super::super::publication_inputs::{VerifiedShipInputs, read_input};

        let mut admitted = verified_from_flags(&flags)?;
        let ship = read_input(flags.required("--ship-packet")?)?;
        let catalog = read_input(flags.required("--retained-catalog")?)?;
        let request = read_input(flags.required("--transaction-request")?)?;
        let git = Git::new(Path::new("."));
        let inputs = VerifiedShipInputs::observe(&admitted, &ship, &catalog, &request, &git)?;
        admitted.revalidate()?;
        inputs.revalidate(&admitted, &git)?;
        let receipt = match action {
            InputAction::Metadata => inputs.receipt(),
            InputAction::RetainedBytes
            | InputAction::PublicationRoute
            | InputAction::RecordStart
            | InputAction::PublishGithub
            | InputAction::PublishCratesIo => {
                let captured = crate::release_github_transaction::capture_retained_inputs(&inputs)?;
                admitted.revalidate()?;
                inputs.revalidate(&admitted, &git)?;
                let request_id = &admitted.packet()?.transaction_request_id;
                let evidence = captured.receipt_evidence(&inputs, request_id)?;
                let retained = retained_receipt(&admitted, &inputs, evidence);
                if !matches!(action, InputAction::RetainedBytes) {
                    let route = route::for_packet(admitted.packet()?)?;
                    if matches!(action, InputAction::PublishGithub) {
                        let (receipt, complete) = github_publish::publish(
                            &mut admitted,
                            route,
                            &inputs,
                            &captured,
                            &request,
                            &git,
                        )?;
                        finish(&out, receipt_name, &receipt, Outcome::Admitted, true, false)?;
                        return if complete {
                            record_completion(&mut admitted, route, &inputs, &git, &receipt, &out)
                        } else {
                            Err(
                                "the GitHub release transaction did not complete; see the receipt"
                                    .into(),
                            )
                        };
                    }
                    let github_payload = if matches!(
                        route.channel(),
                        Channel::GithubPrerelease | Channel::GithubRelease
                    ) {
                        Some(
                            crate::release_github_transaction::inspect_retained_github_payload(
                                &inputs, &captured, &request,
                            )?,
                        )
                    } else {
                        None
                    };
                    if matches!(action, InputAction::PublishCratesIo) {
                        let (receipt, complete) = crates_io::publish(
                            &mut admitted,
                            route,
                            &inputs,
                            &captured,
                            &request,
                            &git,
                        )?;
                        let mut text = serde_json::to_string_pretty(&receipt)
                            .map_err(|error| error.to_string())?;
                        text.push('\n');
                        crate::write_report_in(&out, receipt_name, &text)?;
                        println!("Wrote {}/{receipt_name}", out.display());
                        return if complete {
                            record_completion(&mut admitted, route, &inputs, &git, &receipt, &out)
                        } else {
                            Err(format!(
                                "crates.io publication did not complete: {}",
                                receipt["outcome"].as_str().unwrap_or_default()
                            ))
                        };
                    }
                    if matches!(action, InputAction::RecordStart) {
                        let start = journal::record(&mut admitted, route, &inputs, &git)?;
                        return finish(&out, receipt_name, &start, Outcome::Admitted, true, false);
                    }
                    with_receipt_id(serde_json::json!({
                        "schema": "ripr.release.publication_route.receipt.v1",
                        "route": route.diagnostic(),
                        "concurrency_key": route::concurrency_key(admitted.packet()?)?,
                        "github_payload_custody": github_payload,
                        "retained_inputs": retained,
                        "live_write_authority": false,
                        "execution_start_written": false,
                        "external_mutation_attempts": false,
                        "publication_credentials_requested": false,
                        "outcome": "eligible_for_environment",
                    }))
                } else {
                    retained
                }
            }
        };
        println!("Read-only input inspection; no execution start or publication was performed.");
        finish(&out, receipt_name, &receipt, Outcome::Admitted, true, false)
    })
}

/// The writer's own receipt is already on disk. Post the completed result to
/// the authorization issue, so the packet cannot be resumed or replayed.
fn record_completion(
    admitted: &mut VerifiedWorkflowEvent,
    route: route::PublicationRoute,
    inputs: &super::super::publication_inputs::VerifiedShipInputs,
    git: &Git,
    publication: &serde_json::Value,
    out: &Path,
) -> Result<(), String> {
    with_current_receipt(out, journal::COMPLETION_RECEIPT, || {
        let receipt = journal::record_completion(admitted, route, inputs, git, publication)
            .map_err(|error| {
                format!(
                    "the publication is complete and must not be repeated, but its result is not \
                     confirmed on the authorization issue: {error}. Read that issue; if no \
                     completed record is there, rerun this failed job"
                )
            })?;
        finish(
            out,
            journal::COMPLETION_RECEIPT,
            &receipt,
            Outcome::Admitted,
            true,
            false,
        )
    })
}

fn retained_receipt(
    admitted: &VerifiedWorkflowEvent,
    inputs: &super::super::publication_inputs::VerifiedShipInputs,
    evidence: serde_json::Value,
) -> serde_json::Value {
    with_receipt_id(serde_json::json!({
        "schema": "ripr.release.retained_inputs.receipt.v1",
        "publication_inputs": inputs.receipt(),
        "workflow_event_receipt": admitted.receipt.value,
        "execution_observation": {
            "run_id": admitted.runner.run_id,
            "run_attempt": admitted.runner.run_attempt,
            "workflow_commit": admitted.runner.workflow_commit,
        },
        "capture": evidence,
        "artifact_byte_custody": "captured_and_matched_in_this_invocation",
        "artifact_creation_attempt": "not_established",
        "qualification": "not_evaluated",
        "live_write_authority": false,
        "execution_start_written": false,
        "external_mutation_attempts": false,
        "publication_credentials_requested": false,
        "outcome": "admitted",
    }))
}

#[cfg(test)]
mod tests;
