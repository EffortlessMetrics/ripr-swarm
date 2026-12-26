#![cfg(not(ripr_lib_test_skip = "output"))]
use crate::domain::DiscriminatorShape;
use std::path::PathBuf;

use serde_json::Value;

use super::*;
use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
use crate::analysis::test_grip_evidence::{
    RelatedTestGrip, RelationConfidence, RelationReason, TestGripEvidence,
};
use crate::domain::{
    Confidence, MissingDiscriminatorFact, StageEvidence, StageState, ValueContext, ValueFact,
};
use std::collections::BTreeMap;

#[test]
fn evidence_health_headline_states_the_counts_and_a_next_step() {
    let report = build_evidence_health_report(
        &[
            weak_boundary_seam(),
            weak_boundary_seam_at_line(121),
            opaque_call_seam(),
        ],
        ".".to_string(),
        EvidenceHealthCalibration::not_provided(),
    );
    assert_eq!(
        render_evidence_health_headline(&report),
        "Evidence health (advisory, static evidence only): 3 seams, 2 weakly gripped, 1 ungripped, 2 missing discriminators. See the markdown report for the breakdown; `ripr repair` starts one fix."
    );
}

#[test]
fn evidence_health_counts_core_metrics() -> Result<(), String> {
    let report = build_evidence_health_report(
        &[
            weak_boundary_seam(),
            weak_boundary_seam_at_line(121),
            opaque_call_seam(),
        ],
        ".".to_string(),
        EvidenceHealthCalibration::not_provided(),
    );
    let json = render_evidence_health_json(&report)?;
    let value: Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;

    assert_eq!(value["schema_version"], Value::from("0.2"));
    assert_eq!(value["metrics"]["seams_total"], Value::from(3));
    assert_eq!(value["metrics"]["weakly_gripped_total"], Value::from(2));
    assert_eq!(value["metrics"]["ungripped_total"], Value::from(1));
    assert_eq!(
        value["metrics"]["missing_discriminators_total"],
        Value::from(2)
    );
    assert_eq!(
        count_row(
            &value["metrics"]["missing_discriminator_counts"],
            "amount == threshold"
        )?,
        2
    );
    assert_eq!(value["metrics"]["observed_values_total"], Value::from(2));
    assert_eq!(value["metrics"]["related_tests_total"], Value::from(3));
    assert_eq!(value["metrics"]["opaque_oracle_count"], Value::from(1));
    assert_eq!(
        value["metrics"]["related_test_confidence_counts"]["high"],
        Value::from(2)
    );
    assert_eq!(
        value["metrics"]["oracle_strength_counts"]["unknown"],
        Value::from(1)
    );
    assert_eq!(
        value["evidence_quality"]["canonical_gap_groups_total"],
        Value::from(2)
    );
    assert_eq!(
        value["evidence_quality"]["duplicate_looking_groups_total"],
        Value::from(1)
    );
    assert_eq!(
        value["evidence_quality"]["largest_canonical_groups"][0]["count"],
        Value::from(2)
    );
    assert_eq!(
        value["evidence_quality"]["movement_availability"]["records_with_canonical_gap_id"],
        Value::from(3)
    );
    assert_eq!(
        value["evidence_quality"]["actionability_class_counts"]["actionable_related_test_extension"],
        Value::from(2)
    );
    assert_eq!(
        value["evidence_quality"]["calibration_availability_counts"]["not_imported"],
        Value::from(3)
    );
    assert_eq!(
        value["evidence_quality"]["static_limitation_category_counts"]["activation_static_unknown"],
        Value::from(1)
    );
    assert!(
        value["evidence_quality"]["static_limitation_reason_counts"].is_array(),
        "free-form static limitation reasons must serialize as rows"
    );
    Ok(())
}

#[test]
fn evidence_health_serializes_free_form_counts_as_rows() -> Result<(), String> {
    let mut upper = weak_boundary_seam();
    upper.evidence.missing_discriminators[0].value = "Path".to_string();
    let mut lower = weak_boundary_seam_at_line(121);
    lower.evidence.missing_discriminators[0].value = "path".to_string();
    let report = build_evidence_health_report(
        &[upper, lower],
        ".".to_string(),
        EvidenceHealthCalibration::not_provided(),
    );
    let json = render_evidence_health_json(&report)?;
    let value: Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;

    let rows = &value["metrics"]["missing_discriminator_counts"];
    assert!(rows.is_array());
    assert_eq!(count_row(rows, "Path")?, 1);
    assert_eq!(count_row(rows, "path")?, 1);
    Ok(())
}

#[test]
fn evidence_health_markdown_names_calibration_and_limitations() -> Result<(), String> {
    let report = build_evidence_health_report(
        &[weak_boundary_seam(), opaque_call_seam()],
        ".".to_string(),
        EvidenceHealthCalibration::from_json(
            "target/ripr/reports/mutation-calibration.json".to_string(),
            r#"{
                  "schema_version": "0.2",
                  "summary": {
                    "matched_total": 2,
                    "static_without_runtime_total": 1,
                    "ambiguous_file_line_total": 1,
                    "unmatched_mutants_total": 3
                  },
                  "missed_runtime_signals": [{"id": "runtime-only"}]
                }"#,
        )?,
    );
    let markdown = render_evidence_health_markdown(&report);

    assert!(markdown.contains("RIPR evidence health report"));
    assert!(markdown.contains("Evidence Quality"));
    assert!(markdown.contains("Largest Canonical Gap Groups"));
    assert!(markdown.contains("Evidence-Record Calibration Coverage"));
    assert!(markdown.contains("Top Evidence Quality Risks"));
    assert!(markdown.contains("Matched calibration rows"));
    assert!(markdown.contains("missing_discriminator"));
    assert!(markdown.contains("Categories"));
    assert!(markdown.contains("activation_static_unknown"));
    assert!(markdown.contains("Runtime rows without static seam"));

    // Pin the fixture's risk rows independently of the report's risk vector:
    // four unknown stages, two uncalibrated records, one opaque relation,
    // and one missing discriminator. Zero duplicate groups stay omitted.
    let risks = markdown
        .split_once("## Top Evidence Quality Risks\n\n")
        .ok_or("missing risk section")?
        .1
        .split_once("## Calibration Availability\n\n")
        .ok_or("missing calibration section")?
        .0;
    assert_eq!(
        risks,
        concat!(
            "| Risk | Count | Summary |\n",
            "| --- | ---: | --- |\n",
            "| static_limitations | 4 | Evidence records still contain static limitations. |\n",
            "| uncalibrated_records | 2 | Evidence records do not have imported runtime calibration data. |\n",
            "| low_or_opaque_related_tests | 1 | Related-test evidence includes low-confidence or opaque rankings. |\n",
            "| missing_discriminators | 1 | Headline evidence still lacks concrete discriminator coverage. |\n",
            "\n",
        )
    );
    Ok(())
}

#[test]
fn calibration_totals_come_from_the_producer_metrics_section() -> Result<(), String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../fixtures/boundary_gap/calibration/runtime-fixtures-v1/mutation-calibration.json",
    );
    let contents = std::fs::read_to_string(&path)
        .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    let producer: Value = serde_json::from_str(&contents).map_err(|err| err.to_string())?;
    assert_eq!(producer["metrics"]["matched_total"], 6);

    let calibration = EvidenceHealthCalibration::from_json("fixture".to_string(), &contents)?;

    assert_eq!(calibration.status, "loaded");
    assert_eq!(calibration.matched_total, 6);
    assert_eq!(calibration.static_without_runtime_total, 1);
    assert_eq!(calibration.ambiguous_file_line_total, 1);
    assert_eq!(calibration.unmatched_runtime_total, 1);
    assert_eq!(calibration.runtime_without_static_total, 2);
    Ok(())
}

#[test]
fn calibration_totals_prefer_metrics_over_legacy_summary() -> Result<(), String> {
    let calibration = EvidenceHealthCalibration::from_json(
        "inline".to_string(),
        r#"{"schema_version": "0.3", "metrics": {"matched_total": 4}, "summary": {"matched_total": 9, "unmatched_mutants_total": 2}}"#,
    )?;

    assert_eq!(calibration.matched_total, 4);
    assert_eq!(calibration.unmatched_runtime_total, 2);
    Ok(())
}

#[test]
fn calibration_context_reads_every_schema_ripr_calibrate_wrote() -> Result<(), String> {
    for version in ["0.1", "0.2", "0.3"] {
        let calibration = EvidenceHealthCalibration::from_json(
            "inline".to_string(),
            &format!(r#"{{"schema_version": "{version}", "metrics": {{"matched_total": 5}}}}"#),
        )?;
        assert_eq!(calibration.status, "loaded", "{version}");
        assert_eq!(calibration.matched_total, 5, "{version}");
    }
    // The committed 0.1 producer fixture still loads.
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/boundary_gap/calibration/mutation-calibration.json");
    let contents = std::fs::read_to_string(&path)
        .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    let calibration = EvidenceHealthCalibration::from_json("fixture".to_string(), &contents)?;
    assert_eq!(calibration.status, "loaded");
    Ok(())
}

#[test]
fn calibration_context_refuses_json_that_ripr_calibrate_did_not_write() -> Result<(), String> {
    // #16527: each of these used to report `status: "loaded"`.
    let cases = [
        (
            r#"{"schema_version": "0.9", "tool": "not-ripr", "metrics": {"matched_total": 3}}"#,
            "has schema_version \"0.9\"",
        ),
        (
            r#"{"schema_version": 0.3, "metrics": {"matched_total": 3}}"#,
            "has schema_version 0.3;",
        ),
        (
            r#"{"metrics": {"matched_total": 3}}"#,
            "has no schema_version",
        ),
        (
            r#"{"schema_version": "0.3", "matched_total": 3}"#,
            "has no metrics object",
        ),
        (
            r#"{"schema_version": "0.3", "metrics": [3]}"#,
            "has no metrics object",
        ),
        (r#"[]"#, "has no schema_version"),
    ];
    let long = format!(
        r#"{{"schema_version": "{}", "metrics": {{}}}}"#,
        "9".repeat(500)
    );
    let error = match EvidenceHealthCalibration::from_json("cal.json".to_string(), &long) {
        Ok(calibration) => return Err(format!("a 500-digit version loaded as {calibration:?}")),
        Err(error) => error,
    };
    assert!(error.contains("...; supported schemas"), "{error}");
    assert!(error.len() < 400, "{error}");
    for (contents, expected) in cases {
        let error = match EvidenceHealthCalibration::from_json("cal.json".to_string(), contents) {
            Ok(calibration) => return Err(format!("{contents} loaded as {calibration:?}")),
            Err(error) => error,
        };
        assert!(
            error.contains("mutation calibration context cal.json"),
            "{error}"
        );
        assert!(error.contains(expected), "{contents}: {error}");
        assert!(
            error.contains("regenerate it with `ripr calibrate cargo-mutants"),
            "{error}"
        );
    }
    Ok(())
}

fn weak_boundary_seam() -> ClassifiedSeam {
    weak_boundary_seam_at_line(120)
}

fn count_row(rows: &Value, label: &str) -> Result<usize, String> {
    let rows = rows
        .as_array()
        .ok_or_else(|| "expected count rows array".to_string())?;
    rows.iter()
        .find_map(|row| {
            (row.get("label").and_then(Value::as_str) == Some(label))
                .then(|| row.get("count").and_then(Value::as_u64).unwrap_or(0) as usize)
        })
        .ok_or_else(|| format!("missing count row {label}"))
}

fn weak_boundary_seam_at_line(line: usize) -> ClassifiedSeam {
    let seam = RepoSeam::new(
        "src/pricing.rs",
        "pricing::discount",
        SeamKind::PredicateBoundary,
        line,
        42,
        "amount >= threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount == threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let seam_id = seam.id().clone();
    ClassifiedSeam {
        seam,
        evidence: TestGripEvidence {
            seam_id,
            related_tests: vec![std::sync::Arc::new(RelatedTestGrip {
                assertion_targets_non_function: None,
                test_name: "discounts_large_orders".to_string(),
                file: PathBuf::from("tests/pricing.rs"),
                line: 12,
                test_target: Some(
                    crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                        "discounts_large_orders",
                        std::path::Path::new("tests/pricing.rs"),
                        12,
                    ),
                ),
                oracle_kind: OracleKind::ExactValue,
                oracle_strength: OracleStrength::Strong,
                evidence_summary: "asserts returned discount".to_string(),
                relation_reason: RelationReason::DirectOwnerCall,
                relation_confidence: RelationConfidence::High,
            })],
            reach: StageEvidence::new(StageState::Yes, Confidence::High, "direct call"),
            unresolved_reach_limit: None,
            activate: StageEvidence::new(StageState::Yes, Confidence::High, "value observed"),
            propagate: StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                "return reaches assertion",
            ),
            observe: StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                "assertion is nearby",
            ),
            discriminate: StageEvidence::new(
                StageState::No,
                Confidence::Unknown,
                "boundary value missing",
            ),
            observed_values: vec![
                ValueFact {
                    line: 12,
                    text: "discounted_total(150)".to_string(),
                    value: "150".to_string(),
                    context: ValueContext::FunctionArgument,
                }
                .into(),
            ],
            missing_discriminators: vec![MissingDiscriminatorFact {
                value: "amount == threshold".to_string(),
                reason: "equality boundary not observed".to_string(),
                flow_sink: None,
                shape: DiscriminatorShape::Boundary,
                drafted_boundary: None,
            }],
            new_test_target: None,
            statically_contradicted_related_tests: 0,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        class: SeamGripClass::WeaklyGripped,
    }
}

fn opaque_call_seam() -> ClassifiedSeam {
    let seam = RepoSeam::new(
        "src/pricing.rs",
        "pricing::discount",
        SeamKind::CallPresence,
        180,
        55,
        "apply_discount(amount)",
        RequiredDiscriminator::CallSite {
            target: "apply_discount".to_string(),
        },
        ExpectedSink::SideEffect,
    );
    let seam_id = seam.id().clone();
    ClassifiedSeam {
        seam,
        evidence: TestGripEvidence {
            seam_id,
            related_tests: vec![std::sync::Arc::new(RelatedTestGrip {
                assertion_targets_non_function: None,
                test_name: "discounts_smoke".to_string(),
                file: PathBuf::from("tests/pricing.rs"),
                line: 22,
                test_target: Some(
                    crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                        "discounts_smoke",
                        std::path::Path::new("tests/pricing.rs"),
                        22,
                    ),
                ),
                oracle_kind: OracleKind::Unknown,
                oracle_strength: OracleStrength::Unknown,
                evidence_summary: "helper assertion not classified".to_string(),
                relation_reason: RelationReason::SameTestFile,
                relation_confidence: RelationConfidence::Opaque,
            })],
            reach: StageEvidence::new(StageState::Yes, Confidence::Medium, "same file"),
            unresolved_reach_limit: None,
            activate: StageEvidence::new(
                StageState::Unknown,
                Confidence::Unknown,
                "call target not activated",
            ),
            propagate: StageEvidence::new(
                StageState::Unknown,
                Confidence::Unknown,
                "propagation unknown",
            ),
            observe: StageEvidence::new(StageState::Unknown, Confidence::Unknown, "oracle unknown"),
            discriminate: StageEvidence::new(
                StageState::Unknown,
                Confidence::Unknown,
                "discriminator unknown",
            ),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            statically_contradicted_related_tests: 0,
            new_test_target: None,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        class: SeamGripClass::Ungripped,
    }
}
