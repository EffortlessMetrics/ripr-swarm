#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::build_gap_decision_ledger_report;
use crate::output::gap_decision_ledger::GapDecisionLedgerInput;
use crate::output::gap_decision_ledger::GapDecisionLedgerSourceKind;

#[test]
fn base_deleted_findings_project_to_no_gap_records() -> Result<(), String> {
    // RIPR-SPEC-0152: base-side evidence never becomes a gap record on
    // any authority; the candidate-current twin keeps its record.
    let payload = serde_json::json!({
        "findings": [
            {
                "id": "probe:src_pricing.py:2:python_preview",
                "source_currentness": "base_deleted",
                "classification": "weakly_exposed",
                "probe": {"file": "src/pricing.py", "line": 2, "family": "predicate"},
                "python_repair_card": {
                    "canonical_gap_id": "gap:python:src/pricing.py:calculate_discount:predicate_boundary:predicate:amount>=threshold",
                    "language": "python",
                    "language_status": "preview",
                    "authority_boundary": "preview_advisory_only",
                    "repair_action": "strengthen_existing_test",
                    "changed_owner": "calculate_discount",
                    "changed_behavior": "predicate_boundary changed",
                    "missing_discriminator": "amount == threshold",
                    "suggested_assertion": "Assert the boundary.",
                    "suggested_location": {"test_file": "tests/test_pricing.py", "test_name": "test_smoke"},
                    "verify": {"command": "pytest tests/test_pricing.py::test_smoke"},
                    "receipt": {"command": null, "status": "unavailable_until_python_gap_ledger"},
                    "stop_conditions": ["Stop if the owner cannot be imported."],
                    "limits": ["preview_advisory_only"]
                },
                "related_tests": [{"name": "test_smoke", "file": "tests/test_pricing.py", "line": 4}],
                "oracle_alignment": "direct",
                "alignment_reason": "strong_oracle_observes_owner_name",
                "canonical_gap_id": "gap:python:src/pricing.py:calculate_discount:predicate_boundary:predicate:amount>=threshold"
            }
        ]
    })
    .to_string();
    let report = build_gap_decision_ledger_report(GapDecisionLedgerInput {
        root: "fixtures/probe".to_string(),
        generated_at: "test".to_string(),
        source_kind: GapDecisionLedgerSourceKind::CheckOutput,
        records_path: "fixtures/probe/expected/check.json".to_string(),
        records_json: Ok(payload),
    });
    assert!(
        report.records.is_empty(),
        "base-deleted finding must not become a gap record"
    );
    Ok(())
}
