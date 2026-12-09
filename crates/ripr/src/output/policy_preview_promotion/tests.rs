#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;
use crate::output::value_path::path_value;

fn input(language: &str, candidate_class: &str) -> PreviewPromotionInput {
    PreviewPromotionInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1".to_string(),
        language: language.to_string(),
        candidate_class: candidate_class.to_string(),
        evidence_path: None,
        evidence_json: None,
    }
}

#[test]
fn preview_promotion_default_typescript_is_blocked() {
    let report = build_preview_promotion_report(input("typescript", "boundary_gap"));

    assert!(!report.allowed_now);
    assert_eq!(report.reason, DEFAULT_REASON);
    assert_eq!(report.language_status, "preview");
    assert_eq!(report.target_status, "policy_eligible");
    assert_eq!(report.missing_evidence.len(), 13);
    assert!(report.input_artifacts.is_empty());
    assert!(report.unknowns.is_empty());
}

#[test]
fn preview_promotion_default_python_is_blocked() {
    let report = build_preview_promotion_report(input("python", "boundary_gap"));

    assert!(!report.allowed_now);
    assert_eq!(report.language, "python");
    assert!(
        report
            .required_receipts
            .iter()
            .any(|receipt| receipt.contains("Python boundary_gap"))
    );
}

#[test]
fn preview_promotion_partial_evidence_remains_blocked() {
    let mut input = input("python", "boundary_gap");
    input.evidence_path = Some("preview-evidence.json".to_string());
    input.evidence_json = Some(Ok(r#"{
              "language": "python",
              "language_status": "preview",
              "candidate_class": "boundary_gap",
              "supplied_evidence": ["fixture_corpus_coverage"],
                "static_limit_exclusions": true
            }"#
    .to_string()));
    let report = build_preview_promotion_report(input);

    assert!(!report.allowed_now);
    assert_eq!(report.reason, "preview promotion evidence is incomplete");
    assert!(
        report
            .supplied_evidence
            .iter()
            .any(|evidence| evidence == "static_limit_exclusions")
    );
    assert!(
        report
            .missing_evidence
            .iter()
            .any(|evidence| evidence == "recommendation_calibration")
    );
    assert!(
        report
            .required_repairs
            .iter()
            .any(|repair| repair.contains("false_positive_review"))
    );
}

#[test]
fn preview_promotion_complete_evidence_stays_advisory_until_later_policy() {
    let mut input = input("typescript", "boundary_gap");
    input.evidence_path = Some("preview-evidence.json".to_string());
    input.evidence_json = Some(Ok(r#"{
              "language": "typescript",
              "language_status": "preview",
              "candidate_class": "boundary_gap",
              "supplied_evidence": [
                "fixture_corpus_coverage",
                "static_limit_exclusions",
                "false_positive_review",
                "recommendation_calibration",
                "dogfood_receipts",
                "related_test_accuracy_review",
                "false_repair_packet_review",
                "surface_consistency_review",
                "policy_signoff",
                "baseline_behavior",
                "waiver_suppression_behavior",
                "rollback_path",
                "generated_ci_posture"
              ]
            }"#
    .to_string()));
    let report = build_preview_promotion_report(input);

    assert!(!report.allowed_now);
    assert!(report.missing_evidence.is_empty());
    assert!(
        report
            .reason
            .contains("later explicit promotion policy recognizes")
    );
    assert!(
        !report
            .supplied_evidence
            .iter()
            .any(|evidence| evidence == "mutation_calibration")
    );
}

#[test]
fn preview_promotion_optional_mutation_calibration_does_not_block() {
    let mut input = input("typescript", "boundary_gap");
    input.evidence_path = Some("preview-evidence.json".to_string());
    input.evidence_json = Some(Ok(r#"{
              "supplied_evidence": [
                "fixture_corpus_coverage",
                "static_limit_exclusions",
                "false_positive_review",
                "recommendation_calibration",
                "dogfood_receipts",
                "related_test_accuracy_review",
                "false_repair_packet_review",
                "surface_consistency_review",
                "policy_signoff",
                "baseline_behavior",
                "waiver_suppression_behavior",
                "rollback_path",
                "generated_ci_posture"
              ]
            }"#
    .to_string()));
    let report = build_preview_promotion_report(input);

    assert!(!report.allowed_now);
    assert!(report.missing_evidence.is_empty());
    assert!(
        report
            .required_evidence
            .iter()
            .any(|requirement| requirement.kind == "mutation_calibration" && !requirement.required)
    );
}

#[test]
fn preview_promotion_malformed_evidence_warns() {
    let mut input = input("typescript", "boundary_gap");
    input.evidence_path = Some("preview-evidence.json".to_string());
    input.evidence_json = Some(Ok("{".to_string()));
    let report = build_preview_promotion_report(input);

    assert!(!report.allowed_now);
    assert_eq!(
        report.reason,
        "preview promotion evidence is missing or malformed"
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "preview_promotion_evidence_malformed")
    );
    assert_eq!(report.input_artifacts[0].status, "malformed");
}

#[test]
fn preview_promotion_ignores_supplied_status_promotion() {
    let mut input = input("typescript", "boundary_gap");
    input.evidence_path = Some("preview-evidence.json".to_string());
    input.evidence_json = Some(Ok(r#"{
              "language_status": "policy_eligible",
              "candidate_class": "other_class",
              "language": "python"
            }"#
    .to_string()));
    let report = build_preview_promotion_report(input);

    assert_eq!(report.language_status, "preview");
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "preview_promotion_language_status_ignored")
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "preview_promotion_language_mismatch")
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "preview_promotion_class_mismatch")
    );
}

#[test]
fn preview_promotion_json_and_markdown_are_structured() -> Result<(), String> {
    let report = build_preview_promotion_report(input("typescript", "boundary_gap"));
    let json = render_preview_promotion_json(&report)?;
    let parsed =
        serde_json::from_str::<Value>(&json).map_err(|err| format!("json parse: {err}"))?;
    assert_eq!(
        string_path(&parsed, &["kind"]),
        Some("preview_evidence_promotion_packet".to_string())
    );
    assert_eq!(
        string_path(&parsed, &["language_status"]),
        Some("preview".to_string())
    );
    assert_eq!(
        path_value(&parsed, &["allowed_now"]).and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        path_value(&parsed, &["generated_ci_posture", "may_fail_check"]).and_then(Value::as_bool),
        Some(false)
    );
    let markdown = render_preview_promotion_markdown(&report);
    assert!(markdown.contains("# RIPR Preview Evidence Promotion Packet"));
    assert!(markdown.contains("Language: typescript"));
    assert!(markdown.contains("Allowed now: no"));
    assert!(markdown.contains("may fail check: no"));
    Ok(())
}

#[test]
fn preview_promotion_default_paths_use_dash_class_label() {
    assert_eq!(
        default_preview_promotion_out("typescript", "boundary_gap"),
        "target/ripr/reports/preview-promotion-typescript-boundary-gap.json"
    );
    assert_eq!(
        default_preview_promotion_md_out("typescript", "boundary_gap"),
        "target/ripr/reports/preview-promotion-typescript-boundary-gap.md"
    );
}
