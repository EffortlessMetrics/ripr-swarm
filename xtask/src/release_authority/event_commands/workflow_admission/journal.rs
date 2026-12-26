//! Record the start on the packet's authorization issue before a channel is used,
//! and the completed result afterwards (`completion`).
//! The readback is a checkpoint. It does not authorize a channel operation.

use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use super::route::PublicationRoute;
use super::{ConsumptionRecord, VerifiedWorkflowEvent, with_receipt_id};
use crate::release_authority::github_reader::CommentObservation;
use crate::release_authority::release_authorization_consumption::render_consumption;
use crate::release_authority::release_authorization_packet::CONSUMPTION_RECEIPT_SCHEMA;

mod completion;
mod control;

#[cfg(test)]
pub(super) use completion::{Execution, record_with as record_completion_with};
pub(super) use completion::{RECEIPT as COMPLETION_RECEIPT, record as record_completion};

pub(super) fn record(
    admitted: &mut VerifiedWorkflowEvent,
    route: PublicationRoute,
    ship: &crate::release_authority::publication_inputs::VerifiedShipInputs,
    git: &super::Git,
) -> Result<Value, String> {
    let token = control_token(route)?;
    let control = control::ControlApi::new(&token);
    let (id, login) = control.account()?;
    let (created, marker) = send_site(admitted, "start")?;
    let inputs = admitted.inputs.clone();
    let remote = admitted.remote.clone();
    record_with(
        admitted,
        (id, &login),
        &created,
        &marker,
        || {
            let fresh = VerifiedWorkflowEvent::observe(inputs.clone(), remote.clone())?;
            ship.revalidate(&fresh, git)?;
            Ok(fresh)
        },
        |repository, issue, body| control.post_record(repository, issue, body),
    )
}

/// The control token of the statically named environment job. It writes
/// journal comments only and is never a publication credential.
fn control_token(route: PublicationRoute) -> Result<String, String> {
    let environment = std::env::var("RIPR_RELEASE_ENVIRONMENT")
        .map_err(|_error| "the publication job did not name its environment")?;
    route.check_environment(&environment)?;
    std::env::var("GH_TOKEN")
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "the workflow did not supply its control token".into())
}

/// The record's timestamp and the runner-local send fence for one `kind` of
/// journal record.
fn send_site(admitted: &VerifiedWorkflowEvent, kind: &str) -> Result<(String, PathBuf), String> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_error| "the journal clock precedes the epoch")?
        .as_secs();
    let created = crate::branch_inventory::rfc3339_from_epoch_seconds(
        i64::try_from(timestamp).map_err(|_error| "the journal clock is out of range")?,
    );
    let temp = PathBuf::from(
        std::env::var_os("RUNNER_TEMP").ok_or("the runner temp directory is unavailable")?,
    );
    if !temp.is_absolute() || !temp.is_dir() {
        return Err("the runner temp directory is unavailable".into());
    }
    let key = super::route::concurrency_key(admitted.packet()?)?;
    let marker = temp.join(format!(
        "ripr-publication-{kind}-{}-{key}.intent",
        admitted.runner.run_id
    ));
    Ok((created, marker))
}

/// What a journal record of this run states beyond the identities that every
/// one of its records shares.
struct Statement<'a> {
    state: &'a str,
    channel_result: &'a str,
    aggregate: &'a str,
    credentials_requested: bool,
    credentials_used: bool,
    publication_performed: bool,
}

/// The canonical record of this admitted run: its consumption ID and body.
fn render(
    admitted: &VerifiedWorkflowEvent,
    (id, login): (u64, &str),
    created_at: &str,
    statement: &Statement<'_>,
) -> Result<(String, String), String> {
    let packet = admitted.packet()?;
    let mut channels = packet.authorized_channels();
    channels.sort_by_key(|channel| channel.as_str());
    let channels = channels
        .into_iter()
        .map(|channel| json!({"channel": channel.as_str(), "result": statement.channel_result}))
        .collect::<Vec<_>>();
    let draft = json!({
        "schema": CONSUMPTION_RECEIPT_SCHEMA,
        "repository": {"id": packet.repository_id, "name": packet.repository_name},
        "record": {"issue": packet.record_issue, "purpose": "release_authorization_consumption"},
        "issuer": {"user_id": id, "login": login},
        "authorization_id": packet.authorization_id,
        "event_envelope_id": admitted.durable.envelope.as_ref().ok_or("missing event envelope")?.id,
        "tag_object": admitted.durable.expected_tag_object,
        "run_id": admitted.runner.run_id,
        "state": statement.state,
        "channels": channels,
        "aggregate": statement.aggregate,
        "credentials": {
            "requested": statement.credentials_requested,
            "used": statement.credentials_used,
        },
        "publication_performed": statement.publication_performed,
        "probe_tag_deleted": null,
        "created_at": created_at,
    });
    render_consumption(draft.to_string().as_bytes())
}

pub(super) fn record_with(
    admitted: &mut VerifiedWorkflowEvent,
    (id, login): (u64, &str),
    created_at: &str,
    marker: &Path,
    mut observe: impl FnMut() -> Result<VerifiedWorkflowEvent, String>,
    post: impl FnOnce(&str, u64, &str) -> Result<CommentObservation, String>,
) -> Result<Value, String> {
    admitted.accept_revalidation(observe()?)?;
    let packet = admitted.packet()?;
    ConsumptionRecord::check_account(&admitted.durable.policy, packet, id, login)?;
    let resumed = admitted.start.is_some();
    if !resumed {
        let (expected_id, body) = render(
            admitted,
            (id, login),
            created_at,
            &Statement {
                state: "execution_started",
                channel_result: "not_started",
                aggregate: "pending",
                credentials_requested: false,
                credentials_used: false,
                publication_performed: false,
            },
        )?;
        // Issue comment POST has no compare-and-create or idempotency key. Never
        // repeat it after a process failure or a lost response; only read again.
        let mut intent = reserve_local_send(marker, &expected_id)?;
        let result = post(&packet.repository_name, packet.record_issue, &body);
        if let Ok(reply) = &result {
            retain_comment(&mut intent, reply)?;
        }
        let fresh =
            observe().map_err(|error| format!("start outcome unconfirmed; readback: {error}"))?;
        let start = fresh
            .start
            .as_ref()
            .ok_or("start outcome unconfirmed; no durable start is visible")?;
        if !admitted.same_admission(&fresh)
            || start.comment.id == 0
            || start.record.consumption_id != expected_id
            || start.comment.body != body
            || result.as_ref().is_ok_and(|reply| reply != &start.comment)
        {
            return Err(
                "start readback disagrees with the exact attempted record or workflow".into(),
            );
        }
        if result.is_err() {
            retain_comment(&mut intent, &start.comment)?;
        }
        *admitted = fresh;
    }
    let start = admitted
        .start
        .as_ref()
        .ok_or("execution start is unavailable")?;
    start.record.check_journal_body(&start.comment.body)?;
    if start.comment.id == 0 {
        return Err("the durable start has no positive comment identity".into());
    }
    if !start.record.before_channel_execution() {
        return Err(
            "the start already reports channel activity; reconcile its execution separately".into(),
        );
    }
    if resumed {
        reconcile_local_intent(marker, &start.record.consumption_id, &start.comment)?;
    }
    Ok(with_receipt_id(json!({
        "schema": "ripr.release.publication_start.receipt.v1",
        "repository_id": admitted.runner.repository_id,
        "repository": admitted.runner.repository,
        "authorization_id": start.record.authorization_id,
        "event_envelope_id": start.record.event_envelope_id,
        "transaction_request_id": admitted.packet()?.transaction_request_id,
        "run_id": admitted.runner.run_id,
        "run_attempt": admitted.runner.run_attempt,
        "issue": start.comment.issue,
        "comment_id": start.comment.id,
        "comment_body_sha256": crate::release_authority::sha256_hex(start.comment.body.as_bytes()),
        "consumption_id": start.record.consumption_id,
        "start_post_attempted": !resumed,
        "outcome": if resumed { "existing_start_verified" } else { "new_start_verified" },
        "live_write_authority": false,
        "publication_credentials_requested": false,
        "publication_performed": false,
    })))
}

/// This runner-local send fence only suppresses another POST. An interrupted
/// or uncertain send is reconciled from the remote journal, never from here.
fn reserve_local_send(path: &Path, id: &str) -> Result<std::fs::File, String> {
    let mut file = std::fs::File::create_new(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            "this record's POST was already reserved on this runner; reconcile the authorization issue"
                .to_string()
        } else {
            format!("cannot reserve the journal POST on this runner: {error}")
        }
    })?;
    file.try_lock()
        .map_err(|error| format!("cannot lock the journal POST intent: {error}"))?;
    file.write_all(id.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("cannot retain the journal POST intent: {error}"))?;
    Ok(file)
}

/// A fresh runner can recover a remote record. A runner retaining its own
/// uncertain intent must reconcile that exact intent before reporting success.
fn reconcile_local_intent(
    path: &Path,
    id: &str,
    comment: &CommentObservation,
) -> Result<(), String> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // The first authenticated read on this runner becomes its witness.
            // Exclusive creation refuses two observers racing to pin different IDs.
            let mut intent = reserve_local_send(path, id)?;
            return retain_comment(&mut intent, comment);
        }
        Err(error) => return Err(format!("cannot read the local start intent: {error}")),
    };
    let acknowledged = format!("{id}\n{}\n", comment_fingerprint(comment));
    let mismatch =
        "the runner's retained start intent or POST response differs from the durable record";
    if !metadata.is_file() || metadata.len() > acknowledged.len() as u64 {
        return Err(mismatch.into());
    }
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .append(true)
        .open(path)
        .map_err(|error| format!("cannot open the local start intent: {error}"))?;
    file.try_lock()
        .map_err(|_error| "another sender still owns the runner's local start intent")?;
    file.rewind()
        .map_err(|error| format!("cannot seek the local start intent: {error}"))?;
    let mut retained = Vec::new();
    (&file)
        .take(acknowledged.len() as u64 + 1)
        .read_to_end(&mut retained)
        .map_err(|error| format!("cannot read the local start intent: {error}"))?;
    if retained == id.as_bytes() {
        // An earlier POST was uncertain. Pin the first exact remote readback
        // before reporting success, so a replacement comment is detectable.
        return retain_comment(&mut file, comment);
    }
    if retained != acknowledged.as_bytes() {
        return Err(mismatch.into());
    }
    Ok(())
}

fn retain_comment(file: &mut std::fs::File, comment: &CommentObservation) -> Result<(), String> {
    writeln!(file, "\n{}", comment_fingerprint(comment))
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("cannot retain the observed journal comment: {error}"))
}

fn comment_fingerprint(comment: &CommentObservation) -> String {
    let identity = json!([
        comment.id,
        comment.issue,
        comment.author_id,
        comment.author_login,
        comment.created_at,
        comment.updated_at,
        comment.body,
    ]);
    crate::release_authority::sha256_hex(identity.to_string().as_bytes())
}
