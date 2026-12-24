#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

fn input(readiness: Option<Result<String, String>>) -> PolicyOperationsInput {
    PolicyOperationsInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1".to_string(),
        policy_readiness_path: readiness
            .as_ref()
            .map(|_| "policy-readiness.json".to_string()),
        waiver_aging_path: None,
        suppression_health_path: None,
        baseline_delta_path: None,
        gate_decision_path: None,
        recommendation_calibration_path: None,
        mutation_calibration_path: None,
        preview_boundary_path: None,
        policy_readiness_json: readiness,
        waiver_aging_json: None,
        suppression_health_json: None,
        baseline_delta_json: None,
        gate_decision_json: None,
        recommendation_calibration_json: None,
        mutation_calibration_json: None,
        preview_boundary_json: None,
    }
}

fn readiness(status: &str) -> String {
    format!(
        r#"{{
              "schema_version": "0.1",
              "kind": "policy_readiness",
              "status": "{status}",
              "next_policy_action": "Review the next policy mode.",
              "preview_evidence_boundary": {{
                "state": "healthy",
                "preview_languages": ["typescript"],
                "preview_findings_visible": 1,
                "preview_findings_gate_eligible": 0,
                "preview_findings_ripr_zero_blocking": 0,
                "preview_findings_calibrated_confidence": 0,
                "missing_language_status": 0,
                "static_limits_seen": 1
              }}
            }}"#
    )
}

fn healthy_waiver() -> Result<String, String> {
    Ok(r#"{"schema_version":"0.1","kind":"waiver_aging","status":"advisory","summary":{"waiver_count":1}}"#.to_string())
}

fn healthy_suppression() -> Result<String, String> {
    Ok(r#"{"schema_version":"0.1","kind":"suppression_health","status":"healthy","summary":{"warnings":0,"config_errors":0}}"#.to_string())
}

fn baseline(stale: usize) -> Result<String, String> {
    Ok(format!(
        r#"{{
              "schema_version": "0.1",
              "kind": "baseline_debt_delta",
              "delta": {{
                "still_present": 1,
                "resolved": 0,
                "new_policy_eligible": 0,
                "acknowledged": 0,
                "suppressed": 0,
                "stale_baseline_entry": {stale},
                "invalid_baseline_entry": 0,
                "missing_current_input": 0
              }}
            }}"#
    ))
}

fn with_core_inputs(mut input: PolicyOperationsInput) -> PolicyOperationsInput {
    input.waiver_aging_path = Some("waiver-aging.json".to_string());
    input.waiver_aging_json = Some(healthy_waiver());
    input.suppression_health_path = Some("suppression-health.json".to_string());
    input.suppression_health_json = Some(healthy_suppression());
    input.baseline_delta_path = Some("baseline-debt-delta.json".to_string());
    input.baseline_delta_json = Some(baseline(0));
    input.gate_decision_path = Some("gate-decision.json".to_string());
    input.gate_decision_json = Some(Ok(
        r#"{"schema_version":"0.1","kind":"gate_decision","status":"advisory"}"#.to_string(),
    ));
    input
}

#[test]
fn policy_operations_acknowledgeable_ceiling_blocks_baseline() {
    let mut input = with_core_inputs(input(Some(Ok(readiness("ready_for_acknowledgeable")))));
    input.baseline_delta_json = Some(baseline(1));

    let report = build_policy_operations_report(input);

    assert_eq!(report.current_policy_ceiling, "ready_for_acknowledgeable");
    assert!(
        report
            .safe_to_promote_to
            .iter()
            .any(|assessment| assessment.mode == "visible-only")
    );
    assert!(
        report
            .safe_to_promote_to
            .iter()
            .any(|assessment| assessment.mode == "acknowledgeable")
    );
    assert!(
        report
            .not_safe_to_promote_to
            .iter()
            .any(|assessment| assessment.mode == "baseline-check")
    );
    assert!(
        report
            .promotion_blockers
            .iter()
            .any(|blocker| blocker.kind == "baseline_stale_entries")
    );
}

#[test]
fn policy_operations_baseline_check_ready_allows_baseline() {
    let report = build_policy_operations_report(with_core_inputs(input(Some(Ok(readiness(
        "ready_for_baseline_check",
    ))))));

    assert!(
        report
            .safe_to_promote_to
            .iter()
            .any(|assessment| assessment.mode == "baseline-check")
    );
    assert!(
        report
            .not_safe_to_promote_to
            .iter()
            .any(|assessment| assessment.mode == "calibrated-gate")
    );
}

#[test]
fn policy_operations_calibrated_gate_accepts_missing_optional_mutation() {
    let mut input = with_core_inputs(input(Some(Ok(readiness("ready_for_calibrated_gate")))));
    input.recommendation_calibration_path = Some("recommendation-calibration.json".to_string());
    input.recommendation_calibration_json = Some(Ok(
        r#"{"schema_version":"0.1","kind":"recommendation_calibration","status":"complete"}"#
            .to_string(),
    ));

    let report = build_policy_operations_report(input);

    assert!(
        report
            .safe_to_promote_to
            .iter()
            .any(|assessment| assessment.mode == "calibrated-gate")
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "missing_optional_input")
    );
}

#[test]
fn wrong_mutation_calibration_blocks_only_calibrated_gate() -> Result<(), String> {
    let mut input = with_core_inputs(input(Some(Ok(readiness("ready_for_calibrated_gate")))));
    let path = "mutation-calibration.json".to_string();
    input.mutation_calibration_path = Some(path.clone());
    input.mutation_calibration_json = Some(Ok(
        r#"{"schema_version":"0.4","metrics":{"matched_total":0}}"#.to_string(),
    ));
    let report = build_policy_operations_report(input);
    assert!(
        report
            .input_artifacts
            .iter()
            .any(|artifact| artifact.kind == "mutation_calibration"
                && artifact.status == "malformed")
    );
    let blocker = report
        .promotion_blockers
        .iter()
        .find(|item| item.kind == "mutation_calibration_malformed")
        .ok_or("expected malformed calibration blocker")?;
    assert_eq!(blocker.target_modes, ["calibrated-gate"]);
    assert!(
        report
            .warnings
            .iter()
            .any(|notice| notice.kind == "mutation_calibration_malformed"
                && notice.message.contains("supported schemas"))
    );
    assert!(
        report
            .safe_to_promote_to
            .iter()
            .any(|assessment| assessment.mode == "baseline-check")
    );
    assert!(
        report
            .safe_to_promote_to
            .iter()
            .all(|assessment| !assessment.source_artifacts.contains(&path))
    );
    Ok(())
}

#[test]
fn policy_operations_missing_readiness_is_config_error() {
    let report = build_policy_operations_report(input(None));

    assert_eq!(report.current_policy_ceiling, "config_error");
    assert!(report.safe_to_promote_to.is_empty());
    assert!(
        report
            .promotion_blockers
            .iter()
            .any(|blocker| blocker.kind == "policy_readiness_unavailable")
    );
}

#[test]
fn policy_operations_malformed_readiness_blocks_all_modes() {
    let report = build_policy_operations_report(input(Some(Ok("not json".to_string()))));

    assert!(report.safe_to_promote_to.is_empty());
    assert_eq!(
        report.input_artifacts[0],
        InputArtifact {
            kind: "policy_readiness".to_string(),
            path: Some("policy-readiness.json".to_string()),
            status: "malformed".to_string(),
        }
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "policy_readiness_malformed")
    );
}

#[test]
fn policy_operations_preview_boundary_violation_blocks_stricter_modes() {
    let mut input = with_core_inputs(input(Some(Ok(readiness("ready_for_calibrated_gate")))));
    input.recommendation_calibration_path = Some("recommendation-calibration.json".to_string());
    input.recommendation_calibration_json = Some(Ok(
        r#"{"schema_version":"0.1","kind":"recommendation_calibration","status":"complete"}"#
            .to_string(),
    ));
    input.preview_boundary_path = Some("preview-boundary.json".to_string());
    input.preview_boundary_json = Some(Ok(r#"{
              "schema_version": "0.1",
              "kind": "preview_boundary",
              "preview_languages": ["typescript"],
              "preview_findings_visible": 1,
              "preview_findings_gate_eligible": 1,
              "preview_findings_ripr_zero_blocking": 0,
              "preview_findings_calibrated_confidence": 0
            }"#
    .to_string()));

    let report = build_policy_operations_report(input);

    assert!(
        report
            .safe_to_promote_to
            .iter()
            .any(|assessment| assessment.mode == "acknowledgeable")
    );
    assert!(
        report
            .not_safe_to_promote_to
            .iter()
            .any(|assessment| assessment.mode == "baseline-check")
    );
    assert!(
        report
            .promotion_blockers
            .iter()
            .any(|blocker| blocker.kind == "preview_boundary_violation")
    );
}

#[test]
fn policy_operations_supplied_but_unloaded_readiness_is_missing() {
    let mut input = input(None);
    input.policy_readiness_path = Some("policy-readiness.json".to_string());

    let report = build_policy_operations_report(input);

    assert_eq!(report.current_policy_ceiling, "config_error");
    assert_eq!(
        report.input_artifacts[0],
        InputArtifact {
            kind: "policy_readiness".to_string(),
            path: Some("policy-readiness.json".to_string()),
            status: "missing".to_string(),
        }
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "policy_readiness_missing")
    );
    assert!(
        report
            .promotion_blockers
            .iter()
            .any(|blocker| blocker.kind == "policy_readiness_unavailable")
    );
}

#[test]
fn policy_operations_read_failures_and_optional_malformed_inputs_are_reported() {
    let mut input = with_core_inputs(input(Some(Err(
        "No such file or directory (os error 2)".to_string()
    ))));
    input.policy_readiness_path = Some("policy-readiness.json".to_string());
    input.waiver_aging_json = Some(Err("permission denied".to_string()));
    input.gate_decision_json = Some(Ok("not json".to_string()));
    input.mutation_calibration_path = Some("mutation-calibration.json".to_string());
    input.mutation_calibration_json = Some(Ok("not json".to_string()));
    input.preview_boundary_path = Some("preview-boundary.json".to_string());
    input.preview_boundary_json = Some(Ok("not json".to_string()));

    let report = build_policy_operations_report(input);

    assert_eq!(report.input_artifacts[0].status, "missing");
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "policy_readiness_missing")
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "waiver_aging_unreadable")
    );
    for kind in [
        "gate_decision_malformed",
        "mutation_calibration_malformed",
        "preview_boundary_malformed",
    ] {
        assert!(
            report
                .promotion_blockers
                .iter()
                .any(|blocker| blocker.kind == kind),
            "missing blocker {kind}"
        );
    }
}

#[test]
fn policy_operations_unhealthy_policy_artifacts_block_stricter_modes() {
    let mut input = with_core_inputs(input(Some(Ok(readiness("ready_for_baseline_check")))));
    input.waiver_aging_json = Some(Ok(
        r#"{"schema_version":"0.1","kind":"waiver_aging","status":"config_error"}"#.to_string(),
    ));
    input.suppression_health_json = Some(Ok(
        r#"{"schema_version":"0.1","kind":"suppression_health","status":"warnings"}"#.to_string(),
    ));
    input.baseline_delta_json = Some(Ok(r#"{
              "schema_version": "0.1",
              "kind": "baseline_debt_delta",
              "baseline": {"auto_adopt_new": true},
              "delta": {
                "still_present": 1,
                "resolved": 0,
                "new_policy_eligible": 0,
                "acknowledged": 0,
                "suppressed": 0,
                "stale_baseline_entry": 0,
                "invalid_baseline_entry": 2,
                "missing_current_input": 1
              }
            }"#
    .to_string()));

    let report = build_policy_operations_report(input);

    for kind in [
        "waiver_aging_warning",
        "suppression_health_warnings",
        "baseline_auto_adopt_enabled",
        "baseline_invalid_or_missing_input",
    ] {
        assert!(
            report
                .promotion_blockers
                .iter()
                .any(|blocker| blocker.kind == kind),
            "missing blocker {kind}"
        );
    }
    assert!(
        report
            .baseline_actions
            .iter()
            .any(|action| action == "Repair invalid or missing baseline inputs.")
    );
    assert!(
        report
            .baseline_actions
            .iter()
            .any(|action| action == "Disable automatic baseline adoption before promotion.")
    );
    assert_eq!(
        report.waiver_actions,
        vec!["Repair waiver-aging input before acknowledgement policy.".to_string()]
    );
    assert_eq!(
        report.suppression_actions,
        vec!["Repair suppression-health warnings before tightening policy.".to_string()]
    );
}

#[test]
fn policy_operations_scans_nested_preview_records() {
    let input = with_core_inputs(input(Some(Ok(r#"{
              "schema_version": "0.1",
              "kind": "policy_readiness",
              "status": "ready_for_acknowledgeable",
              "findings": [
                {
                  "language": "typescript",
                  "language_status": "preview",
                  "static_limit_kind": "syntax_only"
                },
                {
                  "language": "python"
                }
              ]
            }"#
    .to_string()))));

    let report = build_policy_operations_report(input);

    assert!(
        report
            .promotion_blockers
            .iter()
            .any(|blocker| blocker.kind == "preview_language_status_missing")
    );
    assert!(
        report
            .preview_boundary_actions
            .iter()
            .any(|action| action.contains("python, typescript"))
    );
}

#[test]
fn policy_operations_no_blockers_uses_default_next_action() {
    let mut input = with_core_inputs(input(Some(Ok(r#"{
              "schema_version": "0.1",
              "kind": "policy_readiness",
              "status": "ready_for_calibrated_gate",
              "preview_evidence_boundary": {
                "state": "healthy",
                "preview_findings_visible": 0,
                "preview_findings_gate_eligible": 0,
                "preview_findings_ripr_zero_blocking": 0,
                "preview_findings_calibrated_confidence": 0,
                "missing_language_status": 0,
                "static_limits_seen": 0
              }
            }"#
    .to_string()))));
    input.recommendation_calibration_path = Some("recommendation-calibration.json".to_string());
    input.recommendation_calibration_json = Some(Ok(
        r#"{"schema_version":"0.1","kind":"recommendation_calibration","status":"complete"}"#
            .to_string(),
    ));

    let report = build_policy_operations_report(input);
    let markdown = render_policy_operations_markdown(&report);

    assert_eq!(
        report.recommended_next_action,
        "Keep policy advisory until a promotion packet is reviewed."
    );
    assert!(report.promotion_blockers.is_empty());
    assert!(markdown.contains("## Cannot Promote To\n\n- none"));
    assert!(markdown.contains("## Top Blockers\n\n- none"));
}

#[test]
fn policy_operations_json_and_markdown_are_structured() -> Result<(), String> {
    let report = build_policy_operations_report(with_core_inputs(input(Some(Ok(readiness(
        "ready_for_baseline_check",
    ))))));

    let json = render_policy_operations_json(&report)?;
    let markdown = render_policy_operations_markdown(&report);

    assert!(json.contains("\"kind\": \"policy_operations\""));
    assert!(json.contains("\"current_policy_ceiling\": \"ready_for_baseline_check\""));
    assert!(json.contains("\"input_artifacts\""));
    assert!(markdown.contains("# RIPR Policy Operations"));
    assert!(markdown.contains("Current ceiling: ready_for_baseline_check"));
    assert!(markdown.contains("## Input Artifacts"));
    Ok(())
}

#[test]
fn notice_lines_render_repository_text_literally() {
    // #17514: notice messages embed supplied paths and input values.
    let mut fixture = input(Some(Ok(readiness("ready_for_baseline_check"))));
    fixture.waiver_aging_path = Some("[pwn](https://evil.example).json".to_string());
    let report = build_policy_operations_report(fixture);
    let markdown = render_policy_operations_markdown(&report);
    let notice = markdown
        .lines()
        .find(|line| line.starts_with("- ") && line.contains("was supplied"))
        .unwrap_or_default();
    assert!(
        notice.contains("\\[pwn\\](https://evil.example).json"),
        "the notice must render the path literally:\n{markdown}"
    );
}
