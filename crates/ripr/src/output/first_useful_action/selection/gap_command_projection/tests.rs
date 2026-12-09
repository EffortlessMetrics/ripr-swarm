#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;
use crate::agent::command_specs::{agent_receipt_command_spec, agent_verify_command_spec};
use crate::output::first_useful_action::{
    FirstUsefulActionInput, build_first_useful_action_report,
};
use serde_json::json;

fn verify_spec() -> CommandSpec {
    agent_verify_command_spec(
        ".",
        "target/ripr/workflow/before.json",
        "target/ripr/workflow/after.json",
        None,
    )
}

fn actionable_gap_record(display: &str, verify_specs: Option<Vec<CommandSpec>>) -> Value {
    let mut record = json!({
        "gap_id": "gap-1",
        "kind": "MissingBoundaryAssertion",
        "language": "rust",
        "language_status": "stable",
        "scope": "pr_local",
        "evidence_class": "predicate_boundary",
        "gap_state": "actionable",
        "policy_state": "new",
        "source_currentness": "candidate_current",
        "repairability": "repairable",
        "repair_route": {
            "route_kind": "AddBoundaryAssertion",
            "target_file": "tests/pricing.rs",
            "assertion_shape": "assert_eq!(discount(100), 90)"
        },
        "verification_commands": [display]
    });
    if let (Some(specs), Value::Object(fields)) = (verify_specs, &mut record) {
        fields.insert("command_specs".to_string(), json!({ "verify": specs }));
    }
    record
}

fn build_gap_report(ledger: &Value) -> FirstUsefulActionReport {
    build_first_useful_action_report(FirstUsefulActionInput {
        gap_base: None,
        root: ".".to_string(),
        generated_at: "2026-08-28T00:00:00Z".to_string(),
        pr_guidance_path: None,
        assistant_proof_path: None,
        gap_ledger_path: Some("gap-ledger.json".to_string()),
        ledger_path: None,
        baseline_delta_path: None,
        receipt_path: None,
        gate_decision_path: None,
        coverage_frontier_path: None,
        editor_context_path: None,
        pr_guidance_sha256: None,
        pr_guidance_json: None,
        assistant_proof_json: None,
        gap_ledger_json: Some(Ok(ledger.to_string())),
        ledger_json: None,
        baseline_delta_json: None,
        receipt_json: None,
        gate_decision_json: None,
        coverage_frontier_json: None,
        editor_context_json: None,
    })
}

fn parsed_gap_ledger(ledger: &Value) -> ParsedSources {
    ParsedSources {
        gap_ledger: Some(ledger.clone()),
        ..ParsedSources::default()
    }
}

#[test]
fn gap_first_action_preserves_the_producer_owned_typed_verify_route() {
    let spec = verify_spec();
    let display = spec.display.clone();
    let ledger = json!({
        "records": [actionable_gap_record(&display, Some(vec![spec.clone()]))]
    });
    let report = build_gap_report(&ledger);

    assert_eq!(report.status, "actionable");
    assert_eq!(report.commands.verify.as_deref(), Some(display.as_str()));
    assert_eq!(
        report
            .commands
            .command_specs
            .as_ref()
            .and_then(|specs| specs.verify.as_ref()),
        Some(&spec)
    );
    assert!(report.warnings.is_empty());
}

#[test]
fn gap_projection_clears_verify_authority_without_a_selected_display_route() {
    let spec = verify_spec();
    let ledger = json!({
        "records": [actionable_gap_record(
            &spec.display,
            Some(vec![spec.clone()]),
        )]
    });
    let parsed = parsed_gap_ledger(&ledger);
    let report = build_gap_report(&ledger);

    let mut without_selection = report.clone();
    without_selection.selected = None;
    let cleared = with_gap_verify_command_spec(without_selection, &parsed);
    assert!(cleared.commands.command_specs.is_none());

    let receipt =
        agent_receipt_command_spec(".", "target/ripr/workflow/verify.json", "seam-1", None);
    let mut without_display = report;
    without_display.commands.verify = None;
    without_display.commands.command_specs = Some(ActionCommandSpecs {
        verify: Some(spec),
        receipt: Some(receipt.clone()),
    });
    let cleared = with_gap_verify_command_spec(without_display, &parsed);
    assert_eq!(
        cleared.commands.command_specs,
        Some(ActionCommandSpecs {
            verify: None,
            receipt: Some(receipt),
        })
    );
}

#[test]
fn gap_projection_preserves_an_existing_receipt_spec() {
    let spec = verify_spec();
    let ledger = json!({
        "records": [actionable_gap_record(&spec.display, Some(vec![spec.clone()]))]
    });
    let parsed = parsed_gap_ledger(&ledger);
    let receipt =
        agent_receipt_command_spec(".", "target/ripr/workflow/verify.json", "seam-1", None);
    let stale = agent_verify_command_spec(
        ".",
        "target/ripr/workflow/stale-before.json",
        "target/ripr/workflow/stale-after.json",
        None,
    );
    let mut report = build_gap_report(&ledger);
    report.commands.command_specs = Some(ActionCommandSpecs {
        verify: Some(stale),
        receipt: Some(receipt.clone()),
    });

    let projected = with_gap_verify_command_spec(report, &parsed);

    assert_eq!(
        projected.commands.command_specs,
        Some(ActionCommandSpecs {
            verify: Some(spec),
            receipt: Some(receipt),
        })
    );
}

#[test]
fn gap_verify_spec_reuses_the_supported_root_array_shape() {
    let spec = verify_spec();
    let display = spec.display.clone();
    let ledger = json!([{
        "gap_id": "gap-1",
        "source_currentness": "candidate_current",
        "verification_commands": [display.clone()],
        "command_specs": { "verify": [spec.clone()] }
    }]);

    assert_eq!(
        producer_gap_verify_spec(Some(&ledger), "gap-1", &display),
        Ok(Some(spec))
    );
}

#[test]
fn gap_first_action_does_not_synthesize_authority_for_legacy_display_text() {
    let spec = verify_spec();
    let ledger = json!({
        "records": [actionable_gap_record(&spec.display, None)]
    });
    let report = build_gap_report(&ledger);

    assert_eq!(
        report.commands.verify.as_deref(),
        Some(spec.display.as_str())
    );
    assert!(report.commands.command_specs.is_none());
    assert!(report.warnings.is_empty());
}

#[test]
fn gap_projection_warns_and_clears_a_drifted_typed_route() {
    let displayed = verify_spec();
    let authoritative_ledger = json!({
        "records": [actionable_gap_record(
            &displayed.display,
            Some(vec![displayed.clone()]),
        )]
    });
    let mut report = build_gap_report(&authoritative_ledger);
    let receipt =
        agent_receipt_command_spec(".", "target/ripr/workflow/verify.json", "seam-1", None);
    report.commands.command_specs = Some(ActionCommandSpecs {
        verify: Some(displayed.clone()),
        receipt: Some(receipt.clone()),
    });

    let drifted = agent_verify_command_spec(
        ".",
        "target/ripr/workflow/other-before.json",
        "target/ripr/workflow/after.json",
        None,
    );
    let drifted_ledger = json!({
        "records": [actionable_gap_record(
            &displayed.display,
            Some(vec![drifted]),
        )]
    });
    let projected = with_gap_verify_command_spec(report, &parsed_gap_ledger(&drifted_ledger));

    assert_eq!(
        projected.commands.verify.as_deref(),
        Some(displayed.display.as_str())
    );
    assert_eq!(
        projected.commands.command_specs,
        Some(ActionCommandSpecs {
            verify: None,
            receipt: Some(receipt),
        })
    );
    assert!(projected.warnings.iter().any(|warning| {
        warning.contains("producer-owned verify specs do not match the selected display route")
    }));
}

#[test]
fn gap_verify_spec_rejects_missing_authority_inputs() {
    let spec = verify_spec();

    assert!(matches!(
        producer_gap_verify_spec(None, "gap-1", &spec.display),
        Err(reason) if reason.contains("no gap ledger input")
    ));

    let empty_ledger = json!({ "records": [] });
    assert!(matches!(
        producer_gap_verify_spec(Some(&empty_ledger), "gap-1", &spec.display),
        Err(reason) if reason.contains("selected gap record gap-1 is missing")
    ));
}

#[test]
fn gap_verify_spec_rejects_an_ambiguous_selected_gap_id() {
    let spec = verify_spec();
    let record = actionable_gap_record(&spec.display, Some(vec![spec.clone()]));
    let ledger = json!({ "records": [record.clone(), record] });
    let result = producer_gap_verify_spec(Some(&ledger), "gap-1", &spec.display);

    assert!(matches!(
        result,
        Err(reason) if reason.contains("selected gap id gap-1 is ambiguous")
    ));
}

#[test]
fn gap_verify_spec_treats_an_empty_typed_collection_as_legacy_only() {
    let spec = verify_spec();
    let ledger = json!({
        "records": [actionable_gap_record(&spec.display, Some(Vec::new()))]
    });

    assert_eq!(
        producer_gap_verify_spec(Some(&ledger), "gap-1", &spec.display),
        Ok(None)
    );
}

#[test]
fn gap_projection_does_not_promote_non_current_source_authority() {
    let spec = verify_spec();
    let mut record = actionable_gap_record(&spec.display, Some(vec![spec.clone()]));
    record["source_currentness"] = json!("historical");
    let ledger = json!({ "records": [record] });
    let report = build_gap_report(&ledger);

    assert!(report.commands.command_specs.is_none());
}

#[test]
fn gap_projection_bounds_warning_gap_id() {
    let spec = verify_spec();
    let long_id = "g".repeat(MAX_WARNING_GAP_ID_CHARS + 40);
    let mut record = actionable_gap_record(&spec.display.clone(), Some(vec![spec]));
    record["gap_id"] = json!(long_id);
    record["command_specs"]["verify"][0]["display"] = json!("different");
    let ledger = json!({ "records": [record] });
    let report = build_gap_report(&ledger);

    let warning = report.warnings.first();
    assert!(warning.is_some());
    if let Some(warning) = warning {
        assert!(warning.len() <= MAX_WARNING_CHARS);
        assert!(warning.contains(&format!("{}...", "g".repeat(MAX_WARNING_GAP_ID_CHARS))));
        assert!(!warning.contains(&"g".repeat(MAX_WARNING_GAP_ID_CHARS + 1)));
    }
}

#[test]
fn gap_verify_spec_rejects_multiple_matching_typed_routes() {
    let spec = verify_spec();
    let mut alternate = spec.clone();
    alternate.timeout_ms += 1;
    let ledger = json!({
        "records": [actionable_gap_record(
            &spec.display,
            Some(vec![spec.clone(), alternate]),
        )]
    });
    let result = producer_gap_verify_spec(Some(&ledger), "gap-1", &spec.display);

    assert!(matches!(
        result,
        Err(reason) if reason.contains("multiple producer-owned verify specs")
    ));
}

#[test]
fn gap_verify_spec_reuses_role_validation_from_the_gap_record_boundary() {
    let displayed = verify_spec();
    let receipt =
        agent_receipt_command_spec(".", "target/ripr/workflow/verify.json", "seam-1", None);
    let ledger = json!({
        "records": [{
            "gap_id": "gap-1",
            "verification_commands": [displayed.display.clone()],
            "command_specs": { "verify": [receipt] }
        }]
    });
    let result = producer_gap_verify_spec(Some(&ledger), "gap-1", &displayed.display);

    assert!(matches!(
        result,
        Err(reason) if reason.contains("does not match verify collection")
    ));
}
