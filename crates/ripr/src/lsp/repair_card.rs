//! RepairCard projection through standard LSP (#4668, RIPR-SPEC-0198).
//!
//! The editor adapter never re-derives card facts: witness binding, portable
//! workspace identity, attempt recency, packet rendering, and card assembly
//! all delegate to the same `app::repair_card_handoff` authorities the CLI
//! `ripr agent card` handoff consumes (#4667). The adapter owns framing only —
//! one bounded copy action ([`seam_repair_card_action`]) and one bounded hover
//! section ([`repair_card_hover_lines`]) — and fails closed (omits the
//! projection) whenever a producer fact cannot be bound. Capability and budget
//! may omit detail on the wire; neither the action nor the hover ever
//! strengthens readiness, actionability, or currentness.

use super::state::AnalysisSnapshot;
use crate::agent::artifact::git_output;
use crate::agent::command_specs::{AgentArtifactRoute, agent_inspection_command_spec};
use crate::analysis::ClassifiedSeam;
use crate::analysis::repair_route::repair_packet_eligibility;
use crate::app::repair_card_handoff::{
    SeamCardFacts, assemble_repair_card, bound_finding_gap_id, card_packet_json,
    evidence_tree_currentness, latest_attempt_for_seam, witness_from_findings,
    workspace_identity_for,
};
use crate::domain::{FixInstructionState, RepairCardDetailState, RepairCardV1};

/// Assemble the same [`RepairCardV1`] the CLI `ripr agent card` handoff
/// builds, from the completed snapshot's own authorities instead of re-running
/// the check pipeline. Returns `None` (fail-closed omission) when any producer
/// fact cannot be bound — the editor surface never reconstructs a card from
/// weaker evidence and never invents the fields the producers refused.
pub(super) fn seam_repair_card(
    entry: &ClassifiedSeam,
    snapshot: &AnalysisSnapshot,
) -> Option<RepairCardV1> {
    let readiness = &repair_packet_eligibility(entry).readiness;
    // The join needs the complete raw inventory, never the diagnostic
    // projection: a non-surfaced inner class is still a same-kind sibling that
    // must out-rank an enclosing surfaced outer seam (#7179). `None` means the
    // inventory was deferred, disabled, or truncated by the repo seam limit —
    // fail closed (omit the card) instead of binding against an incomplete
    // candidate set.
    let candidate_seams = snapshot.repair_card_candidate_seams.as_deref()?;
    let (finding_id, witness) = match witness_from_findings(
        &snapshot.findings,
        entry,
        readiness.canonical_gap_id.as_deref(),
        candidate_seams,
    ) {
        Some((finding_id, witness)) => (Some(finding_id), Some(witness)),
        None => (None, None),
    };
    let finding_gap_id = bound_finding_gap_id(
        &snapshot.findings,
        entry,
        readiness.canonical_gap_id.as_deref(),
        candidate_seams,
    );
    let root = snapshot.root.as_path();
    let seam_id = entry.seam.id().as_str().to_string();
    // The card's semantic identity binds the repository head (the digest
    // input carries the snapshot block), so the editor resolves the same head
    // the CLI producer would. The evidence beside it came from the snapshot's
    // analyzed head: a moved or unrecorded analyzed head fails closed rather
    // than joining older evidence to a newer commit.
    let repository_head = git_output(root, &["rev-parse", "HEAD"])
        .ok()?
        .trim()
        .to_string();
    if snapshot.analyzed_head.as_deref() != Some(repository_head.as_str()) {
        return None;
    }
    let workspace_identity = workspace_identity_for(entry, readiness).ok()?;
    let attempt = latest_attempt_for_seam(root, &seam_id).ok()?;
    // The editor card binds the same producer facts as the CLI handoff: the
    // content-hashed packet renders with the portable root (never the
    // checkout spelling) and both currentness axes project the one bounded
    // dirty-state probe, failing closed to omission when it cannot run.
    let currentness = evidence_tree_currentness(root, entry).ok()?;
    let packet_json = card_packet_json(entry);
    let next_command = agent_inspection_command_spec(
        AgentArtifactRoute::Packet,
        &root.to_string_lossy(),
        &seam_id,
    );
    assemble_repair_card(&SeamCardFacts {
        entry,
        witness: witness.as_ref(),
        finding_id: finding_id.as_deref(),
        finding_gap_id: finding_gap_id.as_deref(),
        unreferenced_new_function:
            crate::app::repair_card_handoff::bound_finding_is_unreferenced_new_function(
                &snapshot.findings,
                entry,
                readiness.canonical_gap_id.as_deref(),
                candidate_seams,
            ),
        attempt: attempt.as_ref(),
        packet_json: &packet_json,
        repository_head: &repository_head,
        workspace_identity: &workspace_identity,
        currentness,
        next_command: Some(next_command),
        // The editor snapshot carries no explicit analysis base.
        analysis_base: None,
    })
    .ok()
}

/// The wire spelling of a typed state enum. Presentation only: the enum
/// remains the authority and this never re-interprets a value.
fn state_wire_name<T: serde::Serialize>(state: &T) -> String {
    serde_json::to_value(state)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".to_string())
}

/// Bounded hover section for one assembled card: canonical identity,
/// instruction state, next-action presence, and per-state detail-family
/// availability counts. Verbatim typed fields only — the card itself, with
/// its stable detail references, rides behind the copy action.
pub(super) fn repair_card_hover_lines(card: &RepairCardV1) -> Vec<String> {
    let mut current = 0usize;
    let mut stale = 0usize;
    let mut unavailable = 0usize;
    let mut other = 0usize;
    for reference in &card.detail_references {
        match reference.state {
            RepairCardDetailState::Current => current += 1,
            RepairCardDetailState::Stale => stale += 1,
            RepairCardDetailState::Unavailable => unavailable += 1,
            RepairCardDetailState::Malformed
            | RepairCardDetailState::WrongRoot
            | RepairCardDetailState::Missing => other += 1,
        }
    }
    let instruction = state_wire_name(&card.instruction.state);
    let mut lines = vec![
        String::new(),
        "## Repair card".to_string(),
        format!("Card: `{}`", card.repair_card_id),
        format!("Instruction: `{instruction}`"),
    ];
    if card.instruction.state == FixInstructionState::Unavailable {
        lines.push("Next action: none (no producer-owned route)".to_string());
    } else {
        match &card.next_action {
            Some(action) => lines.push(format!(
                "Next action: {}",
                crate::output::markdown::code_span(&action.display)
            )),
            None => lines.push("Next action: none (route gate closed)".to_string()),
        }
    }
    lines.push(format!(
        "Detail: {current} current · {stale} stale · {unavailable} unavailable · {other} other of {} families",
        card.detail_references.len()
    ));
    lines
}

#[cfg(test)]
mod tests;
