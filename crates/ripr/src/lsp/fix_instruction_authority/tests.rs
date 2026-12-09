#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;
use crate::domain::{
    DiagnosticConfidence, DiagnosticFixSite, DiagnosticWitness, DiagnosticWitnessLimitation,
};

fn witness_fix_site_ready() -> DiagnosticWitness {
    DiagnosticWitness {
        kind: "static_discriminator_gap".to_string(),
        probe_family: "test".to_string(),
        changed_expression: "expr".to_string(),
        before: None,
        before_condition: None,
        after: None,
        expected_sink: None,
        missing_discriminators: Vec::new(),
        fix_site: Some(DiagnosticFixSite {
            file: "src/lib.rs".to_string(),
            line: 10,
            test_name: "test_foo".to_string(),
            current_oracle: None,
            oracle_kind: "exact_value".to_string(),
            oracle_strength: "strong".to_string(),
            oracle_location: None,
        }),
        suggested_assertion: None,
        explain_command: "ripr explain".to_string(),
        confidence: DiagnosticConfidence {
            value: Some(0.8),
            basis: "static_only".to_string(),
        },
        limitations: Vec::new(),
    }
}

#[test]
fn diagnostic_data_fix_instruction_round_trips() {
    let summary = FixInstructionSummary::from_witness(&witness_fix_site_ready());
    let data = serde_json::json!({ "fix_instruction": summary });
    let diagnostic = Diagnostic {
        data: Some(data),
        ..Diagnostic::default()
    };
    let parsed = summary_for_gap_action(&diagnostic);
    assert_eq!(parsed, summary);
    assert!(!blocks_repair_ready_actions(&parsed));
}

#[test]
fn gap_ledger_actionable_state_with_anchor_is_fix_site_ready() {
    let data = serde_json::json!({
        "source": "gap_decision_ledger",
        "gap_state": "actionable",
        "anchor": { "file": "src/lib.rs", "line": 1 }
    });
    let summary = summary_from_gap_ledger_data(&data);
    assert_eq!(summary.state, FixInstructionState::FixSiteReady);
    assert!(!blocks_repair_ready_actions(&summary));
}

#[test]
fn gap_ledger_static_limit_blocks_repair_ready_actions() {
    let data = serde_json::json!({
        "source": "gap_decision_ledger",
        "gap_state": "actionable",
        "static_limit_kind": "missing_discriminator"
    });
    let summary = summary_from_gap_ledger_data(&data);
    assert!(blocks_repair_ready_actions(&summary));
}

#[test]
fn static_limitation_blocks_repair_ready_actions() {
    let mut witness = witness_fix_site_ready();
    witness.fix_site = None;
    witness.limitations = vec![DiagnosticWitnessLimitation {
        kind: "missing_discriminator_unavailable".to_string(),
        detail: "no safe discriminator".to_string(),
    }];
    let summary = FixInstructionSummary::from_witness(&witness);
    assert!(blocks_repair_ready_actions(&summary));
    assert_eq!(
        disabled_reason_for_instruction_state(&summary),
        Some(ActionDisabledReason::PreviewOrStaticLimitation)
    );
}

#[test]
fn stale_maps_to_stale_snapshot_disabled_reason() {
    let mut witness = witness_fix_site_ready();
    witness.limitations = vec![DiagnosticWitnessLimitation {
        kind: "snapshot_stale".to_string(),
        detail: "stale".to_string(),
    }];
    let summary = FixInstructionSummary::from_witness(&witness);
    assert_eq!(
        disabled_reason_for_instruction_state(&summary),
        Some(ActionDisabledReason::StaleSnapshot)
    );
}
