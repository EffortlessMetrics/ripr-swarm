use super::currentness::{
    BLOCKED_STALE, CURRENT, GapRecordSourceCurrentness, NOT_EVALUATED, QUEUED, STALE,
};
use crate::app::causal_projection::CausalDeltaArtifact;
use crate::output::agent_seam_packets_legacy as legacy;
use crate::output::gap_decision_ledger::GapRecord;
use serde_json::{Value, json};

pub(crate) fn render_agent_gap_record_queue_json_with_currentness(
    root: &str,
    gap_ledger_path: &str,
    records: &[GapRecord],
    language: &str,
    top: usize,
    source_currentness: &GapRecordSourceCurrentness,
) -> Result<String, String> {
    // The typed candidate model is the only assignment authority: validation,
    // ordering, currentness partitioning, and selection all happen here,
    // before any serialization.
    let model = legacy::build_gap_record_queue_model(records, language)?;
    let conflict_counts = legacy::gap_record_queue_conflict_counts(&model.candidates);

    let mut current_total = 0usize;
    let mut stale_total = 0usize;
    let mut not_evaluated_total = 0usize;
    let mut assignable: Vec<(&legacy::GapRecordQueueCandidate, GapRecordSourceCurrentness)> =
        Vec::new();
    let mut blocked: Vec<(&legacy::GapRecordQueueCandidate, GapRecordSourceCurrentness)> =
        Vec::new();
    for candidate in &model.candidates {
        let effective = effective_candidate_currentness(candidate, source_currentness);
        match effective.status.as_str() {
            CURRENT => current_total += 1,
            STALE => stale_total += 1,
            _ => not_evaluated_total += 1,
        }
        if effective.is_assignable() {
            assignable.push((candidate, effective));
        } else {
            blocked.push((candidate, effective));
        }
    }

    // `--top` selects from the live-current assignable frontier only; stale
    // and not_evaluated candidates never consume a bounded assignment slot.
    let packets: Vec<Value> = assignable
        .iter()
        .take(top)
        .enumerate()
        .map(|(index, (candidate, effective))| {
            let mut packet = legacy::gap_record_queue_packet_value(
                candidate,
                &conflict_counts,
                root,
                gap_ledger_path,
                index + 1,
            );
            decorate_packet_currentness(&mut packet, effective)?;
            Ok(packet)
        })
        .collect::<Result<Vec<_>, String>>()?;

    // Blocked candidates stay visible in a separate, bounded, action-free
    // review projection with their typed state, reason, and recovery route.
    let blocked_review_total = blocked.len();
    let blocked_review: Vec<Value> = blocked
        .iter()
        .take(top)
        .map(|(candidate, effective)| blocked_review_entry(candidate, effective))
        .collect();

    let returned = packets.len();
    // Every returned packet is assignable by construction, so the returned
    // assignable count equals the returned count; the unreturned denominator
    // exposes how much assignable frontier `--top` left unrendered.
    let returned_assignable_total = returned;
    let unreturned_assignable_total = assignable.len().saturating_sub(returned_assignable_total);

    let mut envelope = legacy::gap_record_queue_envelope_value(
        root,
        gap_ledger_path,
        &model,
        language,
        top,
        packets,
    );
    let object = envelope
        .as_object_mut()
        .ok_or_else(|| "typed swarm queue renderer must produce an object; regenerate the input with the command that wrote it, then rerun".to_string())?;

    let summary = object
        .get_mut("summary")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "typed swarm queue is missing summary; regenerate the input with the command that wrote it, then rerun".to_string())?;
    summary.insert("current_total".to_string(), json!(current_total));
    summary.insert("stale_total".to_string(), json!(stale_total));
    summary.insert(
        "not_evaluated_total".to_string(),
        json!(not_evaluated_total),
    );
    summary.insert("assignable_total".to_string(), json!(assignable.len()));
    summary.insert(
        "returned_assignable_total".to_string(),
        json!(returned_assignable_total),
    );
    summary.insert(
        "unreturned_assignable_total".to_string(),
        json!(unreturned_assignable_total),
    );
    summary.insert(
        "blocked_total".to_string(),
        json!(stale_total + not_evaluated_total),
    );
    summary.insert(
        "blocked_review_total".to_string(),
        json!(blocked_review_total),
    );
    summary.insert(
        "blocked_review_returned".to_string(),
        json!(blocked_review.len()),
    );

    object.insert("source_currentness".to_string(), source_currentness.json());
    object.insert(
        "assignment_policy".to_string(),
        json!({
            "assignable_when": "queue_state=queued and staleness_status=current",
            "not_evaluated_is_assignable": false,
            "source_currentness_owner": "producer_validated_repo_exposure",
        }),
    );
    object.insert("blocked_review".to_string(), Value::Array(blocked_review));
    if assignable.is_empty() && current_total + stale_total + not_evaluated_total > 0 {
        object.insert("status".to_string(), Value::String("blocked".to_string()));
    }
    let must_not_infer = object
        .get_mut("must_not_infer")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "typed swarm queue is missing must_not_infer; regenerate the input with the command that wrote it, then rerun".to_string())?;
    must_not_infer.push(Value::String(
        "only queue_state=queued with staleness_status=current is assignable; stale and not_evaluated packets are review-only"
            .to_string(),
    ));

    legacy::render_gap_record_queue_envelope_value(envelope)
}

pub(crate) fn render_agent_gap_record_packet_json_with_live_currentness(
    gap_ledger_path: &str,
    record: &GapRecord,
    causal_projection: Option<&CausalDeltaArtifact>,
    source_currentness: &GapRecordSourceCurrentness,
) -> Result<String, String> {
    let legacy_packet = legacy::render_agent_gap_record_packet_json_with_causal(
        gap_ledger_path,
        record,
        causal_projection,
    )?;
    let model = legacy::build_gap_record_queue_model(
        std::slice::from_ref(record),
        record.language.as_str(),
    )?;
    let candidate = model
        .candidates
        .first()
        .ok_or_else(|| "agent packet currentness source did not emit a candidate".to_string())?;
    let effective = effective_candidate_currentness(candidate, source_currentness);

    if effective.is_assignable() {
        let mut envelope = serde_json::from_str::<Value>(&legacy_packet)
            .map_err(|error| format!("parse agent gap packet JSON failed: {error}; regenerate the input with the command that wrote it, then rerun"))?;
        let object = envelope
            .as_object_mut()
            .ok_or_else(|| "agent gap packet renderer must produce an object; regenerate the input with the command that wrote it, then rerun".to_string())?;
        let packet = object
            .get_mut("packets")
            .and_then(Value::as_array_mut)
            .and_then(|packets| packets.first_mut())
            .ok_or_else(|| "agent gap packet renderer is missing its packet; regenerate the input with the command that wrote it, then rerun".to_string())?;
        decorate_packet_currentness(packet, &effective)?;
        object.insert("status".to_string(), Value::String("advisory".to_string()));
        object.insert("source_currentness".to_string(), effective.json());
        let mut rendered = serde_json::to_string_pretty(&envelope)
            .map_err(|error| format!("render current agent gap packet failed: {error}; this is a ripr bug, report it with the command you ran"))?;
        rendered.push('\n');
        return Ok(rendered);
    }

    render_blocked_agent_gap_packet(gap_ledger_path, record, &effective)
}

fn render_blocked_agent_gap_packet(
    gap_ledger_path: &str,
    record: &GapRecord,
    currentness: &GapRecordSourceCurrentness,
) -> Result<String, String> {
    let gap_id = if record.gap_id.trim().is_empty() {
        record.canonical_gap_id.as_str()
    } else {
        record.gap_id.as_str()
    };
    let canonical_gap_id = if record.canonical_gap_id.trim().is_empty() {
        None
    } else {
        Some(record.canonical_gap_id.as_str())
    };
    let envelope = json!({
        "schema_version": crate::app::AGENT_SEAM_PACKET_SCHEMA_VERSION,
        "scope": "repo",
        "source": "gap_decision_ledger",
        "status": "blocked",
        "inputs": {
            "gap_ledger": gap_ledger_path,
        },
        "source_currentness": currentness.json(),
        "packets_total": 0,
        "packets": [],
        "blocked_candidate": {
            "gap_id": gap_id,
            "canonical_gap_id": canonical_gap_id,
            "language": record.language.as_str(),
            "queue_state": currentness.queue_state.as_str(),
            "staleness_status": currentness.status.as_str(),
            "staleness_reason": currentness.reason.as_str(),
            "refresh_commands": &currentness.refresh_commands,
        },
        "must_not_infer": [
            "blocked_candidate is review-only and carries no edit, verify, receipt, or packet command authority",
            "source_currentness=candidate_current does not establish live packet currentness",
            "stale or not_evaluated currentness must be refreshed before assignment"
        ],
    });
    let mut rendered = serde_json::to_string_pretty(&envelope)
        .map_err(|error| format!("render blocked agent gap packet failed: {error}; this is a ripr bug, report it with the command you ran"))?;
    rendered.push('\n');
    Ok(rendered)
}

/// Resolve the effective per-candidate currentness from the typed candidate
/// model. Assignment authority stays with `status == current` — never
/// `status != stale` — so a `not_evaluated` candidate is stop-and-refresh,
/// never assignable by default.
fn effective_candidate_currentness(
    candidate: &legacy::GapRecordQueueCandidate,
    source_currentness: &GapRecordSourceCurrentness,
) -> GapRecordSourceCurrentness {
    let queue_state = candidate.queue_state.as_str();
    let status = candidate.staleness_status.as_str();

    match (queue_state, status) {
        (BLOCKED_STALE, STALE) => GapRecordSourceCurrentness::stale(
            candidate.staleness_reason.as_str(),
            source_currentness.refresh_commands.clone(),
            source_currentness.source_kind.clone(),
            source_currentness.source_path.clone(),
        ),
        (QUEUED, NOT_EVALUATED) | (QUEUED, CURRENT) => source_currentness.clone(),
        (queue_state, status) => GapRecordSourceCurrentness::not_evaluated(
            format!(
                "packet producer emitted unsupported currentness combination queue_state={queue_state}, staleness_status={status}"
            ),
            source_currentness.refresh_commands.clone(),
            source_currentness.source_kind.clone(),
            source_currentness.source_path.clone(),
        ),
    }
}

/// Build the bounded, action-free review projection for one blocked
/// candidate: identity, queue/currentness state, reason, conflict group, and
/// recovery only — no packet, verify, receipt, suggested-test, or edit-surface
/// authority.
fn blocked_review_entry(
    candidate: &legacy::GapRecordQueueCandidate,
    currentness: &GapRecordSourceCurrentness,
) -> Value {
    json!({
        "source_index": candidate.source_index,
        "gap_id": candidate.gap_id.as_str(),
        "canonical_gap_id": candidate.canonical_gap_id.as_ref(),
        "language": candidate.language.as_str(),
        "queue_state": currentness.queue_state.as_str(),
        "staleness_status": currentness.status.as_str(),
        "staleness_reason": currentness.reason.as_str(),
        "conflict_group": candidate.conflict_group.as_str(),
        "assignment": {
            "eligible": false,
            "reason": currentness.reason.as_str(),
        },
        "refresh_commands": json!(&currentness.refresh_commands),
        "refresh_replayable": currentness.refresh_replayable(),
    })
}

fn decorate_packet_currentness(
    packet: &mut Value,
    currentness: &GapRecordSourceCurrentness,
) -> Result<(), String> {
    let object = packet
        .as_object_mut()
        .ok_or_else(|| "agent packet currentness target must be an object; regenerate the input with the command that wrote it, then rerun".to_string())?;
    object.insert(
        "queue_state".to_string(),
        Value::String(currentness.queue_state.clone()),
    );
    object.insert(
        "staleness_status".to_string(),
        Value::String(currentness.status.clone()),
    );
    object.insert(
        "staleness_reason".to_string(),
        Value::String(currentness.reason.clone()),
    );
    object.insert("source_currentness".to_string(), currentness.json());
    object.insert(
        "assignment".to_string(),
        json!({
            "eligible": currentness.is_assignable(),
            "reason": if currentness.is_assignable() {
                "producer-validated live-current packet"
            } else {
                currentness.reason.as_str()
            },
        }),
    );
    if !currentness.is_assignable() {
        strip_assignment_authority(object);
        object.insert(
            "refresh_commands".to_string(),
            json!(&currentness.refresh_commands),
        );
    }
    Ok(())
}

fn strip_assignment_authority(object: &mut serde_json::Map<String, Value>) {
    for field in [
        "packet_command_args",
        "verify_command",
        "receipt_command",
        "verification_commands",
        "command_specs",
        "suggested_test_file",
        "suggested_test_name",
        "allowed_edit_surface",
        "allowed_files",
        "forbidden_files",
    ] {
        object.remove(field);
    }
}

#[cfg(test)]
#[path = "render_tests.rs"]
mod tests;
