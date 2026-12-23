#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

fn input() -> PolicyReadinessInput {
    PolicyReadinessInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1".to_string(),
        gate_decision_path: None,
        baseline_delta_path: None,
        recommendation_calibration_path: None,
        mutation_calibration_path: None,
        waiver_aging_path: None,
        suppression_health_path: None,
        repo_config_path: None,
        previous_readiness_path: None,
        gate_decision_json: None,
        baseline_delta_json: None,
        recommendation_calibration_json: None,
        mutation_calibration_json: None,
        waiver_aging_json: None,
        suppression_health_json: None,
        repo_config_json: None,
        previous_readiness_json: None,
    }
}

fn supply_gate(input: &mut PolicyReadinessInput, body: &str) {
    input.gate_decision_path = Some("target/ripr/reports/gate-decision.json".to_string());
    input.gate_decision_json = Some(Ok(body.to_string()));
}

fn supply_baseline(input: &mut PolicyReadinessInput, body: &str) {
    input.baseline_delta_path = Some("target/ripr/reports/baseline-debt-delta.json".to_string());
    input.baseline_delta_json = Some(Ok(body.to_string()));
}

fn gate_body(decisions: &str) -> String {
    format!(
        r#"{{
              "schema_version": "0.1",
              "status": "advisory",
              "policy": {{"mode": "visible-only"}},
              "summary": {{"blocking": 1, "acknowledged": 2, "advisory": 3, "suppressed": 4, "not_applicable": 5}},
              "decisions": {decisions}
            }}"#
    )
}

fn clean_baseline_body() -> &'static str {
    r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {"still_present": 2, "resolved": 1, "new_policy_eligible": 0, "acknowledged": 0, "suppressed": 0, "stale_baseline_entry": 0, "invalid_baseline_entry": 0, "missing_current_input": 0}
        }"#
}

fn healthy_suppression_health_body() -> &'static str {
    r#"{
          "schema_version": "0.1",
          "kind": "suppression_health",
          "status": "healthy",
          "summary": {"suppressions": 1, "missing_owner": 0, "missing_reason": 0, "stale": 0, "overbroad_scope": 0, "unknown_selector": 0, "preview_without_preview_label": 0, "warnings": 0, "config_errors": 0}
        }"#
}

#[test]
fn missing_inputs_keep_report_advisory() -> Result<(), String> {
    let report = build_policy_readiness_report(input());
    assert_eq!(report.status, "advisory_only");
    assert_eq!(report.recommended_mode, "advisory-only");
    assert_eq!(report.unknowns.len(), 8);
    let rendered = render_policy_readiness_json(&report)?;
    assert!(rendered.contains("\"kind\": \"policy_readiness\""));
    assert!(rendered.contains("\"recommended_mode\": \"advisory-only\""));
    Ok(())
}

#[test]
fn gate_and_baseline_inputs_enable_baseline_check_readiness() -> Result<(), String> {
    let mut input = input();
    supply_gate(
        &mut input,
        r#"{
              "schema_version": "0.1",
              "status": "advisory",
              "mode": "visible-only",
              "summary": {"blocking": 0, "acknowledged": 0, "advisory": 1, "suppressed": 0, "not_applicable": 0},
              "decisions": [{
                "decision": "advisory",
                "language": "typescript",
                "language_status": "preview",
                "static_limit_kind": "dynamic_dispatch"
              }]
            }"#,
    );
    supply_baseline(&mut input, clean_baseline_body());

    let report = build_policy_readiness_report(input);
    assert_eq!(report.status, "ready_for_baseline_check");
    assert_eq!(report.recommended_mode, "baseline-check");
    assert_eq!(report.preview_evidence_boundary.preview_findings_visible, 1);
    assert_eq!(report.preview_evidence_boundary.static_limits_seen, 1);
    assert_eq!(
        report
            .preview_evidence_boundary
            .preview_findings_gate_eligible,
        0
    );
    assert_eq!(
        report
            .preview_evidence_boundary
            .preview_findings_ripr_zero_blocking,
        0
    );
    assert_eq!(
        report
            .preview_evidence_boundary
            .preview_findings_calibrated_confidence,
        0
    );
    let rendered = render_policy_readiness_markdown(&report);
    assert!(rendered.contains("Recommended mode: baseline-check"));
    assert!(rendered.contains("gate_eligible: 0"));
    Ok(())
}

#[test]
fn failed_gate_decision_blocks_every_readiness_promotion() -> Result<(), String> {
    let mut input = input();
    supply_gate(
        &mut input,
        r#"{
              "schema_version": "0.1",
              "kind": "gate_decision",
              "status": "config_error",
              "config_errors": ["gate evaluate requires --pr-guidance <path> or --gap-ledger <path>"],
              "summary": {"blocking": 0, "acknowledged": 0, "advisory": 0, "suppressed": 0, "not_applicable": 0},
              "decisions": []
            }"#,
    );
    supply_baseline(&mut input, clean_baseline_body());

    let report = build_policy_readiness_report(input);
    assert_eq!(report.status, "config_error");
    // The summary booleans must agree with the top-level status: a
    // failed gate blocks every ready flag, not just the status string
    // (#6095 review).
    assert!(!report.summary.visible_only_ready);
    assert!(!report.summary.acknowledgeable_ready);
    assert!(!report.summary.baseline_check_ready);
    assert!(!report.summary.calibrated_gate_ready);
    assert!(!report.summary.blocking_ready);
    // The blocking axis must agree too: a failed gate is config_error
    // there, not healthy (#6095 review).
    assert_eq!(report.blocking_readiness.state, "config_error");
    assert!(
        report
            .blocking_readiness
            .evidence
            .contains(&"gate_status=config_error".to_string())
    );
    assert!(
        report
            .blocking_readiness
            .next_action
            .contains("Repair the gate-decision evaluation")
    );
    let rendered = render_policy_readiness_json(&report)?;
    assert!(
        rendered.contains("\"status\": \"config_error\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("reports status config_error"),
        "{rendered}"
    );
    assert!(!rendered.contains("ready_for_"), "{rendered}");
    assert!(
        rendered.contains("\"visible_only_ready\": false"),
        "{rendered}"
    );
    assert!(rendered.contains("\"blocking_ready\": false"), "{rendered}");
    Ok(())
}

#[test]
fn gate_only_is_visible_only_ready_and_preserves_gate_facts() -> Result<(), String> {
    let mut input = input();
    supply_gate(&mut input, &gate_body("[]"));

    let report = build_policy_readiness_report(input);

    assert_eq!(report.status, "ready_for_visible_only");
    assert_eq!(report.recommended_mode, "visible-only");
    assert_eq!(report.blocking_readiness.state, "healthy");
    assert!(report.summary.visible_only_ready);
    assert!(!report.summary.baseline_check_ready);
    assert!(
        report
            .blocking_readiness
            .evidence
            .contains(&"gate_status=advisory".to_string())
    );
    assert!(
        report
            .blocking_readiness
            .evidence
            .contains(&"current_gate_mode=visible-only".to_string())
    );
    assert!(
        report
            .blocking_readiness
            .evidence
            .contains(&"blocking_candidates=1".to_string())
    );
    let rendered = render_policy_readiness_json(&report)?;
    assert!(rendered.contains("\"status\": \"ready_for_visible_only\""));
    Ok(())
}

#[test]
fn waiver_and_suppression_inputs_enable_acknowledgeable_readiness() {
    let mut input = input();
    supply_gate(&mut input, &gate_body("[]"));
    input.waiver_aging_path = Some("target/ripr/reports/waiver-aging.json".to_string());
    input.waiver_aging_json = Some(Ok(r#"{"schema_version":"0.1"}"#.to_string()));
    input.suppression_health_path = Some("target/ripr/reports/suppression-health.json".to_string());
    input.suppression_health_json = Some(Ok(healthy_suppression_health_body().to_string()));

    let report = build_policy_readiness_report(input);

    assert_eq!(report.status, "ready_for_acknowledgeable");
    assert_eq!(report.recommended_mode, "acknowledgeable");
    assert!(report.summary.acknowledgeable_ready);
    assert_eq!(report.waiver_health.state, "healthy");
    assert_eq!(report.suppression_health.state, "healthy");
    assert_eq!(
        report.next_policy_action,
        "Use acknowledgement only with visible waiver and suppression evidence."
    );
}

#[test]
fn suppression_health_warning_blocks_acknowledgeable_readiness() {
    let mut input = input();
    supply_gate(&mut input, &gate_body("[]"));
    input.waiver_aging_path = Some("target/ripr/reports/waiver-aging.json".to_string());
    input.waiver_aging_json = Some(Ok(r#"{"schema_version":"0.1"}"#.to_string()));
    input.suppression_health_path = Some("target/ripr/reports/suppression-health.json".to_string());
    input.suppression_health_json = Some(Ok(
        r#"{
              "schema_version": "0.1",
              "kind": "suppression_health",
              "status": "warning",
              "summary": {"suppressions": 1, "missing_owner": 0, "missing_reason": 0, "stale": 1, "overbroad_scope": 0, "unknown_selector": 0, "preview_without_preview_label": 0, "warnings": 1, "config_errors": 0}
            }"#
        .to_string(),
    ));

    let report = build_policy_readiness_report(input);

    assert_eq!(report.status, "ready_for_visible_only");
    assert!(!report.summary.acknowledgeable_ready);
    assert_eq!(report.suppression_health.state, "warning");
    assert_eq!(report.warnings.len(), 1);
}

#[test]
fn calibration_input_promotes_baseline_check_to_calibrated_gate() {
    let mut input = input();
    supply_gate(&mut input, &gate_body("[]"));
    supply_baseline(&mut input, clean_baseline_body());
    input.recommendation_calibration_path =
        Some("target/ripr/reports/recommendation-calibration.json".to_string());
    input.recommendation_calibration_json = Some(Ok(r#"{"schema_version":"0.1"}"#.to_string()));
    input.mutation_calibration_path =
        Some("target/ripr/reports/mutation-calibration.json".to_string());
    input.mutation_calibration_json = Some(Ok(
        r#"{"schema_version":"0.1","summary":{"matched_total":0}}"#.to_string(),
    ));

    let mut wrong = input.clone();
    wrong.mutation_calibration_json = Some(Ok(r#"{"schema_version":"0.1"}"#.to_string()));
    let refused = build_policy_readiness_report(wrong);
    assert_eq!(refused.status, "config_error");
    assert!(!refused.summary.calibrated_gate_ready);
    assert!(
        supplied_input_failures(&refused)
            .iter()
            .any(|reason| reason.contains("has no metrics object"))
    );

    let report = build_policy_readiness_report(input);

    assert_eq!(report.status, "ready_for_calibrated_gate");
    assert_eq!(report.recommended_mode, "calibrated-gate");
    assert!(report.summary.calibrated_gate_ready);
    assert_eq!(report.calibration_health.state, "healthy");
    assert!(
        report
            .calibration_health
            .evidence
            .contains(&"mutation_calibration=supplied".to_string())
    );
}

#[test]
fn auto_adopt_new_keeps_baseline_check_not_ready() {
    let mut input = input();
    supply_gate(&mut input, &gate_body("[]"));
    supply_baseline(
        &mut input,
        r#"{
              "schema_version": "0.1",
              "policy": {"auto_adopt_new": true},
              "delta": {"new_policy_eligible": 0}
            }"#,
    );

    let report = build_policy_readiness_report(input);

    assert_eq!(report.status, "ready_for_visible_only");
    assert!(!report.summary.baseline_check_ready);
    assert_eq!(report.baseline_health.state, "not_ready");
    assert_eq!(
        report.baseline_health.next_action,
        "Disable auto-adopt-new; baseline refresh must be shrink-only."
    );
}

#[test]
fn preview_language_without_status_is_warning_not_gate_eligibility() {
    let mut input = input();
    supply_gate(
        &mut input,
        &gate_body(
            r#"[{
                  "decision": "advisory",
                  "language": "python",
                  "static_limit_kind": "dynamic_dispatch"
                }]"#,
        ),
    );

    let report = build_policy_readiness_report(input);

    assert_eq!(report.status, "advisory_only");
    assert_eq!(report.recommended_mode, "advisory-only");
    assert_eq!(report.preview_evidence_boundary.state, "warning");
    assert_eq!(report.preview_evidence_boundary.missing_language_status, 1);
    assert_eq!(
        report
            .preview_evidence_boundary
            .preview_findings_gate_eligible,
        0
    );
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(report.warnings[0].kind, "preview_language_status_missing");
}

#[test]
fn supplied_input_read_failures_are_config_errors() {
    let mut input = input();
    input.gate_decision_path = Some("target/ripr/reports/gate-decision.json".to_string());
    input.gate_decision_json = Some(Err("read failed".to_string()));
    input.baseline_delta_path = Some("target/ripr/reports/baseline-debt-delta.json".to_string());

    let report = build_policy_readiness_report(input);

    assert_eq!(report.status, "config_error");
    assert_eq!(report.blocking_readiness.state, "config_error");
    assert_eq!(report.baseline_health.state, "config_error");
    assert_eq!(report.warnings.len(), 2);
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "invalid_input")
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "missing_supplied_input")
    );
}

#[test]
fn baseline_alias_counters_surface_warning_state() {
    let mut input = input();
    supply_gate(&mut input, &gate_body("[]"));
    supply_baseline(
        &mut input,
        r#"{
              "schema_version": "0.1",
              "baseline": {"auto_adopt_new": false},
              "debt_delta": {
                "still_present": 4,
                "resolved": 3,
                "new_policy_eligible": 2,
                "acknowledged": 1,
                "suppressed": 1,
                "stale": 1,
                "invalid": 1,
                "missing_input": 1
              }
            }"#,
    );

    let report = build_policy_readiness_report(input);

    assert_eq!(report.status, "ready_for_visible_only");
    assert!(!report.summary.baseline_check_ready);
    assert_eq!(report.baseline_health.state, "warning");
    for evidence in [
        "still_present=4",
        "resolved=3",
        "new_policy_eligible=2",
        "acknowledged=1",
        "suppressed=1",
        "stale=1",
        "invalid=1",
        "missing_input=1",
        "auto_adopt_new=false",
    ] {
        assert!(
            report
                .baseline_health
                .evidence
                .contains(&evidence.to_string())
        );
    }
}

#[test]
fn invalid_calibration_input_is_config_error() {
    let mut input = input();
    input.recommendation_calibration_path =
        Some("target/ripr/reports/recommendation-calibration.json".to_string());
    input.recommendation_calibration_json = Some(Ok(r#"{"schema_version":"0.1"}"#.to_string()));
    input.mutation_calibration_path =
        Some("target/ripr/reports/mutation-calibration.json".to_string());
    input.mutation_calibration_json = Some(Ok("{".to_string()));

    let report = build_policy_readiness_report(input);

    assert_eq!(report.status, "config_error");
    assert_eq!(report.calibration_health.state, "config_error");
    assert_eq!(report.calibration_health.warnings.len(), 1);
    assert!(
        report.calibration_health.warnings[0]
            .message
            .contains("invalid JSON")
    );
}

#[test]
fn invalid_supplied_input_is_config_error() -> Result<(), String> {
    let mut input = input();
    input.gate_decision_path = Some("target/ripr/reports/gate-decision.json".to_string());
    input.gate_decision_json = Some(Ok("{".to_string()));
    let report = build_policy_readiness_report(input);
    assert_eq!(report.status, "config_error");
    assert_eq!(report.recommended_mode, "advisory-only");
    assert_eq!(report.warnings.len(), 1);
    let rendered = render_policy_readiness_json(&report)?;
    assert!(rendered.contains("\"status\": \"config_error\""));
    assert!(rendered.contains("invalid JSON"));
    Ok(())
}
