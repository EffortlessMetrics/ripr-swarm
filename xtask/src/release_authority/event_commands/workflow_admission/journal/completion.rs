//! Record the completed channel result of this run (ripr#1652, ripr#1646).
//!
//! It runs inside the writer's own process, after that writer's last fresh
//! read showed the whole transaction public and exact, so no receipt file can
//! claim a completion. Only completion is recorded. A stopped or uncertain
//! publication keeps its `execution_started` state: this run may still resume
//! it, and closing it as failed is the owner's decision.

use std::path::Path;

use serde_json::{Value, json};

use super::super::route::PublicationRoute;
use super::super::{
    Durable, Git, LiveReader, VerifiedWorkflowEvent, live_durable, with_receipt_id,
};
use super::{
    ConsumptionRecord, Statement, control, control_token, render, reserve_local_send,
    retain_comment, send_site,
};
use crate::release_authority::github_reader::CommentObservation;
use crate::release_authority::publication_inputs::VerifiedShipInputs;
use crate::release_authority::release_authorization_consumption::State;
use crate::release_authority::release_authorization_packet::Channel;

pub(in super::super) const RECEIPT: &str = "publication-completion-receipt.json";

/// What the completed writer did with its credential, as the record's public
/// booleans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) struct Execution {
    pub(in super::super) credentials_used: bool,
    pub(in super::super) publication_performed: bool,
}

impl Execution {
    /// `attempted` is whether this attempt sent any write. A rerun that sent
    /// none cannot rule out a write by an earlier attempt of the same run, so
    /// it reports one. The GitHub writer also reads with its publication
    /// credential; the crates.io writer uses its credential for uploads only.
    pub(in super::super) fn of(channel: Channel, attempted: bool, run_attempt: u64) -> Self {
        let publication_performed = attempted || run_attempt > 1;
        Self {
            credentials_used: publication_performed || channel != Channel::CratesIo,
            publication_performed,
        }
    }
}

pub(in super::super) fn record(
    admitted: &mut VerifiedWorkflowEvent,
    route: PublicationRoute,
    ship: &VerifiedShipInputs,
    git: &Git,
    publication: &Value,
) -> Result<Value, String> {
    let attempted = publication["publication_attempted"]
        .as_bool()
        .ok_or("the writer did not state whether it attempted a write")?;
    let execution = Execution::of(route.channel(), attempted, admitted.runner.run_attempt);
    let token = control_token(route)?;
    let control = control::ControlApi::new(&token);
    let (id, login) = control.account()?;
    let (created, marker) = send_site(admitted, "completion")?;
    let inputs = admitted.inputs.clone();
    let remote = admitted.remote.clone();
    record_with(
        admitted,
        (id, &login),
        (&created, &marker),
        execution,
        || {
            let fresh = VerifiedWorkflowEvent::observe(inputs.clone(), remote.clone())?;
            ship.revalidate(&fresh, git)?;
            Ok(fresh)
        },
        // A recorded completion is no longer an admitted event, so the
        // readback observes the durable state itself.
        || live_durable(&inputs, &remote, &LiveReader::new(), git),
        |repository, issue, body| control.post_record(repository, issue, body),
    )
}

pub(in super::super) fn record_with(
    admitted: &mut VerifiedWorkflowEvent,
    (id, login): (u64, &str),
    (created_at, marker): (&str, &Path),
    execution: Execution,
    observe: impl FnOnce() -> Result<VerifiedWorkflowEvent, String>,
    readback: impl FnOnce() -> Result<Durable, String>,
    post: impl FnOnce(&str, u64, &str) -> Result<CommentObservation, String>,
) -> Result<Value, String> {
    admitted.accept_revalidation(observe()?)?;
    let packet = admitted.packet()?;
    ConsumptionRecord::check_account(&admitted.durable.policy, packet, id, login)?;
    let start = admitted
        .start
        .as_ref()
        .ok_or("this run has no durable execution start to complete")?;
    let (expected_id, body) = render(
        admitted,
        (id, login),
        created_at,
        &Statement {
            state: State::CompletedExact.as_str(),
            channel_result: State::CompletedExact.as_str(),
            aggregate: State::CompletedExact.as_str(),
            credentials_requested: true,
            credentials_used: execution.credentials_used,
            publication_performed: execution.publication_performed,
        },
    )?;
    // As for the start: one POST, then only reads.
    let mut intent = reserve_local_send(marker, &expected_id)?;
    let result = post(&packet.repository_name, packet.record_issue, &body);
    if let Ok(reply) = &result {
        retain_comment(&mut intent, reply)?;
    }
    let fresh = readback().map_err(|error| format!("completion readback: {error}"))?;
    if fresh.packet() != Some(packet)
        || fresh.expected_tag_object != admitted.durable.expected_tag_object
    {
        return Err("the authorization changed while its completion was recorded".into());
    }
    if fresh.consumption.state != State::CompletedExact {
        return Err(format!(
            "the authorization reads `{}` after the completion POST: {}",
            fresh.consumption.state.as_str(),
            fresh.consumption.detail
        ));
    }
    let index = fresh
        .consumption_index
        .as_ref()
        .map_err(|error| format!("completion readback: {}: {}", error.kind, error.detail))?;
    if !index.contains(&start.comment) {
        return Err("the durable start changed while its completion was recorded".into());
    }
    let mut seen = index
        .iter()
        .filter(|comment| comment.id != 0 && comment.author_id == id && comment.body == body);
    let comment = match (seen.next(), seen.next()) {
        (Some(comment), None) => comment,
        _ => return Err("the exact attempted completion is not visible exactly once".into()),
    };
    if result.as_ref().is_ok_and(|reply| reply != comment) {
        return Err("the completion POST response differs from the durable record".into());
    }
    if result.is_err() {
        retain_comment(&mut intent, comment)?;
    }
    Ok(with_receipt_id(json!({
        "schema": "ripr.release.publication_completion.receipt.v1",
        "repository_id": admitted.runner.repository_id,
        "repository": admitted.runner.repository,
        "authorization_id": packet.authorization_id,
        "event_envelope_id": start.record.event_envelope_id,
        "transaction_request_id": packet.transaction_request_id,
        "run_id": admitted.runner.run_id,
        "run_attempt": admitted.runner.run_attempt,
        "issue": comment.issue,
        "comment_id": comment.id,
        "comment_body_sha256": crate::release_authority::sha256_hex(comment.body.as_bytes()),
        "consumption_id": expected_id,
        "execution_start": {
            "comment_id": start.comment.id,
            "consumption_id": start.record.consumption_id,
        },
        "consumption_state": fresh.consumption.state.as_str(),
        "credentials_used": execution.credentials_used,
        "publication_performed": execution.publication_performed,
        "outcome": "completion_recorded",
        "live_write_authority": false,
    })))
}
