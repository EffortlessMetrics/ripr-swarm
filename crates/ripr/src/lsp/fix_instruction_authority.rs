//! Shared fix-instruction authority for LSP surfaces (#1663 / #1895).
//!
//! Diagnostics and hover derive [`FixInstructionSummary`] from the witness;
//! code actions must consume the same summary instead of re-inferring
//! actionability from optional fields.

use super::action_contract::ActionDisabledReason;
use crate::analysis::ClassifiedSeam;
use crate::analysis::repair_route::{
    RepairPacketIneligibility, cross_language_test_target_unresolved, repair_packet_eligibility,
};
use crate::domain::{DiagnosticWitness, EvidenceState, FixInstructionState, FixInstructionSummary};
use crate::output::agent_seam_packets::suggested_assertion_for_classified_seam;
use serde_json::Value;
use tower_lsp_server::ls_types::Diagnostic;

fn json_str<'a>(data: &'a Value, key: &str) -> Option<&'a str> {
    data.get(key).and_then(Value::as_str)
}

fn summary_from_diagnostic_data(data: &Value) -> Option<FixInstructionSummary> {
    if let Some(value) = data.get("fix_instruction") {
        return serde_json::from_value(value.clone()).ok();
    }
    let witness: DiagnosticWitness = serde_json::from_value(data.get("witness")?.clone()).ok()?;
    Some(FixInstructionSummary::from_witness(&witness))
}

fn summary_from_gap_ledger_data(data: &Value) -> FixInstructionSummary {
    if let Some(summary) = summary_from_diagnostic_data(data) {
        return summary;
    }
    let gap_state = json_str(data, "gap_state");
    if gap_state.is_some_and(|state| state.contains("stale")) {
        return FixInstructionSummary {
            state: FixInstructionState::Stale,
            has_fix_site: false,
            has_suggested_assertion: false,
            limitation_kinds: vec!["snapshot_stale".to_string()],
            instruction_semantic_id: None,
            instruction_instance_id: None,
        };
    }
    if json_str(data, "static_limit_kind").is_some()
        || json_str(data, "evidence_class").is_some_and(|value| value == "static_limitation")
    {
        return FixInstructionSummary {
            state: FixInstructionState::StaticLimitation,
            has_fix_site: false,
            has_suggested_assertion: false,
            limitation_kinds: vec!["static_limitation".to_string()],
            instruction_semantic_id: None,
            instruction_instance_id: None,
        };
    }
    if gap_state.is_some_and(EvidenceState::is_actionable_word) {
        let has_fix_site = data.get("anchor").is_some()
            || data
                .get("repair_route")
                .and_then(|route| route.get("target_file"))
                .is_some();
        return FixInstructionSummary {
            state: if has_fix_site {
                FixInstructionState::FixSiteReady
            } else {
                FixInstructionState::InspectOnly
            },
            has_fix_site,
            has_suggested_assertion: false,
            limitation_kinds: Vec::new(),
            instruction_semantic_id: None,
            instruction_instance_id: None,
        };
    }
    FixInstructionSummary::unavailable()
}

/// The kind a not-yet-repairable seam carries: it fails the producer-owned
/// repair-packet flip, so ripr has no bounded test to point at yet.
const REPAIR_ROUTE_NOT_READY: &str = "repair_route_not_ready";

/// The seam's own fix-instruction summary, from the producer-owned
/// repair-packet flip (`repair_packet_eligibility`, RIPR-SPEC-0087 §8).
///
/// A seam passing the flip is `fix_site_ready`: the flip is the gate the
/// seam hover and code action share (#13716). Their separate start command
/// gate also respects a bound no-path finding (#4668).
/// `ripr agent repair` re-checks more at start time (proposal identity, a
/// held inline target, the dirty-tree premise, an ignored build directory)
/// and refuses with nothing started; the editor does not claim those.
/// The seam is not re-derived from a `ripr check` finding witness: that is
/// a finding-level projection keyed by a different id family, and on the
/// same change it can report no related test while the seam holds one, which
/// withheld the start on every real seam diagnostic.
fn summary_for_seam(seam: &ClassifiedSeam) -> FixInstructionSummary {
    let limitation = |kind: &str| FixInstructionSummary {
        state: FixInstructionState::StaticLimitation,
        has_fix_site: false,
        has_suggested_assertion: false,
        limitation_kinds: vec![kind.to_string()],
        instruction_semantic_id: None,
        instruction_instance_id: None,
    };
    if cross_language_test_target_unresolved(seam) {
        return limitation("cross_language_target_unresolved");
    }
    match repair_packet_eligibility(seam).ineligibility {
        None => {}
        // Real static limitations ripr cannot trace keep that name.
        Some(
            RepairPacketIneligibility::CrossLanguageOracleVisibilityUnresolved
            | RepairPacketIneligibility::CrossLanguageTestTargetUnresolved,
        ) => return limitation("cross_language_target_unresolved"),
        Some(RepairPacketIneligibility::NamedStaticLimitation) => {
            return limitation("static_limitation");
        }
        // No bounded test target yet: not a limitation of what ripr can see.
        Some(
            RepairPacketIneligibility::ClassNotHeadlineEligible
            | RepairPacketIneligibility::RouteNotReady,
        ) => return limitation(REPAIR_ROUTE_NOT_READY),
    }
    FixInstructionSummary {
        state: FixInstructionState::FixSiteReady,
        has_fix_site: true,
        has_suggested_assertion: suggested_assertion_for_classified_seam(seam).is_some(),
        limitation_kinds: Vec::new(),
        instruction_semantic_id: None,
        instruction_instance_id: None,
    }
}

/// Summary for a seam-addressed action: an explicit diagnostic payload
/// first, then the seam's own producer-owned repair-packet flip.
pub(super) fn summary_for_seam_action(
    diagnostic: &Diagnostic,
    seam: &ClassifiedSeam,
) -> FixInstructionSummary {
    if let Some(data) = diagnostic.data.as_ref()
        && let Some(summary) = summary_from_diagnostic_data(data)
    {
        return summary;
    }
    summary_for_seam(seam)
}

/// Summary for a gap-addressed action from embedded witness/fix_instruction
/// or producer-owned gap-ledger fields.
pub(super) fn summary_for_gap_action(diagnostic: &Diagnostic) -> FixInstructionSummary {
    diagnostic
        .data
        .as_ref()
        .map(summary_from_gap_ledger_data)
        .unwrap_or_else(FixInstructionSummary::unavailable)
}

/// Repair-packet and agent-loop actions require the shared `fix_site_ready`
/// vocabulary today; other states stay inspect-only or inert.
pub(super) fn blocks_repair_ready_actions(summary: &FixInstructionSummary) -> bool {
    summary.state != FixInstructionState::FixSiteReady
}

pub(super) fn disabled_reason_for_instruction_state(
    summary: &FixInstructionSummary,
) -> Option<ActionDisabledReason> {
    use ActionDisabledReason::{PreviewOrStaticLimitation, RepairRouteNotReady, StaleSnapshot};
    match summary.state {
        FixInstructionState::FixSiteReady => None,
        FixInstructionState::Stale => Some(StaleSnapshot),
        // Only a real static limitation names one; a seam that merely has no
        // bounded test yet must not be blamed on a language boundary (#13716).
        FixInstructionState::StaticLimitation
            if summary
                .limitation_kinds
                .iter()
                .any(|kind| kind == REPAIR_ROUTE_NOT_READY) =>
        {
            Some(RepairRouteNotReady)
        }
        FixInstructionState::StaticLimitation => Some(PreviewOrStaticLimitation),
        // No limitation was named and no fix site is known: ripr simply has
        // not picked a test to extend, which is not a language boundary.
        FixInstructionState::InspectOnly | FixInstructionState::Unavailable => {
            Some(RepairRouteNotReady)
        }
    }
}

#[cfg(test)]
mod tests;
