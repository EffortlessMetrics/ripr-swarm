#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;

fn report_with(
    coverage_json: Option<Result<String, String>>,
    ledger_json: Option<Result<String, String>>,
    baseline_delta_json: Option<Result<String, String>>,
    zero_status_json: Option<Result<String, String>>,
) -> CoverageGripFrontierReport {
    build_coverage_grip_frontier_report(CoverageGripFrontierInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1000".to_string(),
        coverage_path: coverage_json
            .as_ref()
            .map(|_| "target/ripr/reports/coverage-summary.json".to_string()),
        ledger_path: ledger_json
            .as_ref()
            .map(|_| "target/ripr/reports/pr-evidence-ledger.json".to_string()),
        baseline_delta_path: baseline_delta_json
            .as_ref()
            .map(|_| "target/ripr/reports/baseline-debt-delta.json".to_string()),
        zero_status_path: zero_status_json
            .as_ref()
            .map(|_| "target/ripr/reports/ripr-zero-status.json".to_string()),
        coverage_json,
        ledger_json,
        baseline_delta_json,
        zero_status_json,
    })
}

#[test]
fn coverage_grip_frontier_reports_flat_coverage_with_improved_grip() -> Result<(), String> {
    let coverage = r#"{
          "coverage_delta_percent": 0.0,
          "ripr_visible_unresolved_delta": -3,
          "quadrants": {
            "covered_with_ripr_gap": 4,
            "covered_without_ripr_gap": 20,
            "uncovered_with_ripr_gap": 2,
            "uncovered_without_ripr_gap": 8
          }
        }"#;
    let ledger = r#"{
          "movement": {
            "new_policy_eligible": 1,
            "baseline_resolved": 3,
            "baseline_still_present": 2,
            "acknowledged": 1,
            "suppressed": 0,
            "blocking_candidates": 0,
            "visible_unresolved": 4
          }
        }"#;
    let report = report_with(
        Some(Ok(coverage.to_string())),
        Some(Ok(ledger.to_string())),
        None,
        None,
    );

    let rendered = render_coverage_grip_frontier_json(&report)?;
    assert!(rendered.contains(r#""kind": "coverage_grip_frontier""#));
    assert!(rendered.contains(r#""delta_percent": "0""#));
    assert!(rendered.contains(r#""visible_unresolved_delta": -3"#));
    assert!(rendered.contains("behavioral grip improved without line-coverage movement"));
    let markdown = render_coverage_grip_frontier_markdown(&report);
    assert!(markdown.contains("Coverage axis:"));
    assert!(markdown.contains("Baseline gaps resolved: 3"));
    assert!(markdown.contains("Covered with RIPR gap: 4"));
    Ok(())
}

#[test]
fn coverage_grip_frontier_keeps_missing_coverage_advisory() -> Result<(), String> {
    let delta = r#"{"delta":{"new_policy_eligible":2,"resolved":0,"still_present":5,"acknowledged":1,"suppressed":1}}"#;
    let report = report_with(None, None, Some(Ok(delta.to_string())), None);
    let rendered = render_coverage_grip_frontier_json(&report)?;

    assert!(rendered.contains(r#""status": "not_available""#));
    assert!(rendered.contains(r#""source": "baseline_debt_delta""#));
    assert!(rendered.contains("coverage input not supplied"));
    assert!(
        rendered
            .contains("Coverage is execution evidence; RIPR is static behavioral grip evidence")
    );
    Ok(())
}

#[test]
fn coverage_grip_frontier_reports_incomplete_without_ripr_movement() -> Result<(), String> {
    let report = report_with(
        Some(Ok(r#"{"coverage_delta_percent": 2.0}"#.to_string())),
        None,
        None,
        None,
    );
    let rendered = render_coverage_grip_frontier_json(&report)?;

    assert!(rendered.contains(r#""status": "incomplete""#));
    assert!(rendered.contains("RIPR movement input missing"));
    assert!(rendered.contains("coverage is execution evidence, not adequacy"));
    Ok(())
}

#[test]
fn coverage_grip_frontier_warns_on_invalid_inputs() -> Result<(), String> {
    let zero = r#"{"ripr_zero":{"visible_unresolved":1,"new_policy_eligible":0,"blocking_candidates":0},"baseline":{"resolved":1,"still_present":1}}"#;
    let report = report_with(
        Some(Ok("{}".to_string())),
        Some(Err("read ledger failed".to_string())),
        None,
        Some(Ok(zero.to_string())),
    );
    let rendered = render_coverage_grip_frontier_json(&report)?;

    assert!(rendered.contains("read ledger failed"));
    assert!(rendered.contains("coverage input has no supported coverage/grip frontier fields"));
    assert!(rendered.contains(r#""source": "ripr_zero_status""#));
    Ok(())
}

#[test]
fn coverage_grip_frontier_parses_string_encoded_numbers() -> Result<(), String> {
    let coverage = r#"{
          "coverage_delta_percent": "0.00",
          "ripr_visible_unresolved_delta": "-2",
          "quadrants": {
            "covered_with_ripr_gap": "4",
            "covered_without_ripr_gap": "20",
            "uncovered_with_ripr_gap": "2.0",
            "uncovered_without_ripr_gap": "8"
          }
        }"#;
    let ledger = r#"{
          "movement": {
            "new_policy_eligible": "1",
            "baseline_resolved": "2",
            "baseline_still_present": "3",
            "acknowledged": "0",
            "suppressed": "0",
            "blocking_candidates": "0",
            "visible_unresolved": "4"
          }
        }"#;
    let report = report_with(
        Some(Ok(coverage.to_string())),
        Some(Ok(ledger.to_string())),
        None,
        None,
    );
    let rendered = render_coverage_grip_frontier_json(&report)?;

    assert!(rendered.contains(r#""baseline_resolved": 2"#));
    assert!(rendered.contains(r#""uncovered_with_ripr_gap": 2"#));
    assert!(rendered.contains(r#""visible_unresolved_delta": -2"#));
    assert!(rendered.contains("behavioral grip improved without line-coverage movement"));
    Ok(())
}

#[test]
fn coverage_grip_frontier_falls_back_when_preferred_source_lacks_metric() -> Result<(), String> {
    let ledger = r#"{"movement":{"new_policy_eligible":0}}"#;
    let delta = r#"{"delta":{"resolved":7,"still_present":11,"acknowledged":2,"suppressed":1}}"#;
    let report = report_with(
        None,
        Some(Ok(ledger.to_string())),
        Some(Ok(delta.to_string())),
        None,
    );
    let rendered = render_coverage_grip_frontier_json(&report)?;

    assert!(rendered.contains(r#""source": "pr_evidence_ledger""#));
    assert!(rendered.contains(r#""new_policy_eligible": 0"#));
    assert!(rendered.contains(r#""baseline_resolved": 7"#));
    assert!(rendered.contains(r#""baseline_still_present": 11"#));
    assert!(rendered.contains(r#""acknowledged": 2"#));
    assert!(rendered.contains(r#""suppressed": 1"#));
    Ok(())
}

#[test]
fn coverage_grip_frontier_skips_empty_preferred_sources() -> Result<(), String> {
    let zero = r#"{"ripr_zero":{"visible_unresolved":5,"new_policy_eligible":1,"blocking_candidates":0},"baseline":{"resolved":2,"still_present":4}}"#;
    let report = report_with(
        None,
        Some(Ok("{}".to_string())),
        None,
        Some(Ok(zero.to_string())),
    );
    let rendered = render_coverage_grip_frontier_json(&report)?;

    assert!(rendered.contains(r#""source": "ripr_zero_status""#));
    assert!(rendered.contains(r#""visible_unresolved": 5"#));
    assert!(rendered.contains(r#""baseline_resolved": 2"#));
    Ok(())
}
