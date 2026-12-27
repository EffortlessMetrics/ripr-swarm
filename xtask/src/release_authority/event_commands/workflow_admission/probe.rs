//! The reserved probe (ripr#1501): prove on a real tag event that the release
//! controller admits exactly that event and still cannot publish it.
//!
//! `verify-probe` runs in the triggered workflow. It uses the same live
//! admission as a publication, then asks the production route and writer owners
//! for their refusal of this packet. `render-probe-consumed` runs after the
//! owner deleted the tag. Both only read; posting a record and deleting the tag
//! stay with the owner.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use super::super::super::release_authorization_consumption::{RemoteTag, render_consumption};
use super::super::super::release_authorization_packet::{
    CONSUMPTION_RECEIPT_SCHEMA, Profile, TransactionKind,
};
use super::{
    ConsumptionRecord, DEFAULT_OUT, Durable, Flags, Git, Outcome, Packet, State,
    VerifiedWorkflowEvent, WORKFLOW_FLAGS, finish, github_publish, route, verified_from_flags,
    with_current_receipt, with_receipt_id,
};

const RECEIPT: &str = "probe-receipt.json";
const CLEANUP_RECORD: &str = "probe-cleanup-pending-comment.md";
const CONSUMED_RECORD: &str = "probe-consumed-comment.md";

pub(super) fn verify(args: &[String]) -> Result<(), String> {
    let flags = Flags::parse(args, &WORKFLOW_FLAGS)?;
    let out = PathBuf::from(flags.get("--out").unwrap_or(DEFAULT_OUT));
    with_current_receipt(&out, CLEANUP_RECORD, || Ok(()))?;
    with_current_receipt(&out, RECEIPT, || {
        let mut admitted = verified_from_flags(&flags)?;
        admitted.revalidate()?;
        let (receipt, comment) = evaluate(&admitted, &now()?, |repository, tag| {
            crate::release_github_transaction::published_release_exists(repository, tag)
        })?;
        crate::write_report_in(&out, CLEANUP_RECORD, &comment)?;
        println!(
            "Read-only probe verification; no record, ref or publication was written.\n\
             Before deleting the probe tag, the owner posts {}/{CLEANUP_RECORD} on issue {}.",
            out.display(),
            admitted.packet()?.record_issue
        );
        finish(&out, RECEIPT, &receipt, Outcome::Admitted, true, false)
    })
}

/// The probe's receipt and the owner's first record. `release_exists` reads
/// whether a published GitHub Release is bound to the probe tag.
pub(super) fn evaluate(
    admitted: &VerifiedWorkflowEvent,
    created_at: &str,
    release_exists: impl FnOnce(&str, &str) -> Result<bool, String>,
) -> Result<(Value, String), String> {
    let packet = admitted.packet()?;
    let (envelope_id, tag_object) = probe_identity(packet, &admitted.durable)?;
    if admitted.start.is_some() {
        return Err("a probe never records a publication start, but one is visible".into());
    }
    // The packet matrix already forbids these. Read the parsed packet again, so
    // the receipt states what this event could reach and not what it should.
    if !packet.authorized_channels().is_empty()
        || !packet.subjects.is_empty()
        || !packet.environments.is_empty()
    {
        return Err("the probe packet names a channel, subject or environment".into());
    }
    let refusals = [
        (
            "publication_route",
            route::for_packet(packet).map(|route| route.environment().to_string()),
        ),
        ("publication_concurrency", route::concurrency_key(packet)),
        (
            "github_release_writer",
            github_publish::authorization_for(packet, Some(tag_object))
                .map(|authorization| authorization.profile),
        ),
    ]
    .into_iter()
    .map(|(owner, answer)| match answer {
        Err(refusal) => Ok(json!({"owner": owner, "refusal": refusal})),
        Ok(value) => Err(format!("{owner} accepted a probe packet as `{value}`")),
    })
    .collect::<Result<Vec<_>, String>>()?;
    let tag = packet
        .event_ref
        .as_deref()
        .and_then(|full_ref| full_ref.strip_prefix("refs/tags/"))
        .ok_or("the probe packet names no tag")?;
    if release_exists(&packet.repository_name, tag)? {
        return Err(format!(
            "a published GitHub Release exists for `{tag}`; treat it as an incident and keep the evidence"
        ));
    }
    let (consumption_id, comment) = record(
        packet,
        (envelope_id, tag_object, admitted.runner.run_id),
        (State::CleanupPending, "completed_exact"),
        created_at,
    )?;
    let receipt = with_receipt_id(json!({
        "schema": "ripr.release.probe.receipt.v1",
        "repository_id": admitted.runner.repository_id,
        "repository": admitted.runner.repository,
        "authorization_id": packet.authorization_id,
        "event_envelope_id": envelope_id,
        "tag": {"ref": packet.event_ref, "object": tag_object},
        "source": {"commit": packet.source_commit, "tree": packet.source_tree},
        "workflow": {
            "path": packet.workflow_path,
            "blob": packet.workflow_blob,
            "commit": packet.workflow_commit,
        },
        "run_id": admitted.runner.run_id,
        "run_attempt": admitted.runner.run_attempt,
        "classification": {
            "reserved_probe": packet.profile == Profile::ReservedProbe,
            "public_rc": packet.profile == Profile::PublicRc,
            "stable_core": packet.profile == Profile::StableCore,
            "stable_channel_continuation": packet.profile == Profile::StableChannelContinuation,
        },
        "publication_refusals": refusals,
        "published_github_release_for_tag": false,
        "workflow_event_receipt": admitted.receipt.value,
        "cleanup_pending_consumption_id": consumption_id,
        "not_evaluated": [
            "server, crate and VSIX production",
            "attestation",
            "ship packet, retained catalog and transaction request",
            "draft releases, which a read-only token cannot see",
            "crates.io and marketplace inventories",
            "tag deletion",
        ],
        "live_write_authority": false,
        "execution_start_written": false,
        "external_mutation_attempts": false,
        "publication_credentials_requested": false,
        "outcome": "admitted_without_publication_route",
    }));
    Ok((receipt, comment))
}

pub(super) fn render_consumed(args: &[String]) -> Result<(), String> {
    let flags = Flags::parse(args, &WORKFLOW_FLAGS)?;
    let out = PathBuf::from(flags.get("--out").unwrap_or(DEFAULT_OUT));
    with_current_receipt(&out, CONSUMED_RECORD, || {
        let git = Git::new(Path::new("."));
        let durable = super::super::durable(&flags, &git, flags.required("--remote")?)?;
        let comment = consumed(&durable, &now()?)?;
        crate::write_report_in(&out, CONSUMED_RECORD, &comment)?;
        println!(
            "The exact probe tag is absent. Rendered {}/{CONSUMED_RECORD}; nothing was posted.",
            out.display()
        );
        Ok(())
    })
}

/// The owner's last record. It is rendered only when the remote no longer
/// holds the tag and the first record already names this probe's run, so a
/// deletion can never be recorded without evidence that the probe ran.
pub(super) fn consumed(durable: &Durable, created_at: &str) -> Result<String, String> {
    let packet = durable.packet().ok_or_else(|| {
        format!(
            "the probe record is not a live authorization: {}",
            durable.receipt.reasons.join("; ")
        )
    })?;
    let (envelope_id, tag_object) = probe_identity(packet, durable)?;
    match &durable.remote {
        RemoteTag::Absent => {}
        RemoteTag::Present(_) => return Err("the probe tag still exists; delete it first".into()),
        RemoteTag::Unavailable(reason) => {
            return Err(format!("the probe tag could not be read: {reason}"));
        }
        RemoteTag::NotTagBacked => return Err("the probe packet names no tag".into()),
    }
    if durable.consumption.state != State::CleanupPending {
        return Err(format!(
            "the authorization issue must hold this probe's cleanup_pending record and nothing later; found {}: {}",
            durable.consumption.state.as_str(),
            durable.consumption.detail
        ));
    }
    let index = durable
        .consumption_index
        .as_ref()
        .map_err(|error| format!("consumption index: {}: {}", error.kind, error.detail))?;
    let mut pending = index
        .iter()
        .filter_map(|comment| {
            ConsumptionRecord::checked_comment(&durable.policy, packet, comment)
                .ok()
                .flatten()
        })
        .filter(|record| record.state == State::CleanupPending);
    let (Some(record_of_run), None) = (pending.next(), pending.next()) else {
        return Err("exactly one cleanup_pending record must be visible".into());
    };
    if record_of_run.event_envelope_id != envelope_id {
        return Err("the cleanup_pending record names another event".into());
    }
    record(
        packet,
        (envelope_id, tag_object, record_of_run.run_id),
        (State::Consumed, record_of_run.aggregate()),
        created_at,
    )
    .map(|(_, comment)| comment)
}

fn probe_identity<'a>(packet: &Packet, durable: &'a Durable) -> Result<(&'a str, &'a str), String> {
    if packet.profile != Profile::ReservedProbe || packet.transaction_kind != TransactionKind::Probe
    {
        return Err("the authorization is not a reserved probe".into());
    }
    let envelope = durable
        .envelope
        .as_ref()
        .ok_or("no event envelope was derived")?;
    let tag_object = durable
        .expected_tag_object
        .as_deref()
        .ok_or("no reserved tag object was derived")?;
    Ok((&envelope.id, tag_object))
}

/// One probe consumption record. The packet's issuer is named as its writer,
/// because the workflow's own token cannot post a record that counts.
fn record(
    packet: &Packet,
    (envelope_id, tag_object, run_id): (&str, &str, u64),
    (state, aggregate): (State, &str),
    created_at: &str,
) -> Result<(String, String), String> {
    let draft = json!({
        "schema": CONSUMPTION_RECEIPT_SCHEMA,
        "repository": {"id": packet.repository_id, "name": packet.repository_name},
        "record": {"issue": packet.record_issue, "purpose": "release_authorization_consumption"},
        "issuer": {"user_id": packet.issuer_id, "login": packet.issuer_login},
        "authorization_id": packet.authorization_id,
        "event_envelope_id": envelope_id,
        "tag_object": tag_object,
        "run_id": run_id,
        "state": state.as_str(),
        "channels": [],
        "aggregate": aggregate,
        "credentials": {"requested": false, "used": false},
        "publication_performed": false,
        "probe_tag_deleted": state == State::Consumed,
        "created_at": created_at,
    });
    render_consumption(draft.to_string().as_bytes())
}

fn now() -> Result<String, String> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_error| "the record clock precedes the epoch")?
        .as_secs();
    Ok(crate::branch_inventory::rfc3339_from_epoch_seconds(
        i64::try_from(seconds).map_err(|_error| "the record clock is out of range")?,
    ))
}
