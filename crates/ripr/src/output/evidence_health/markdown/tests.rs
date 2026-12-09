#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use std::collections::BTreeMap;

use super::super::{
    EvidenceHealthCalibration, EvidenceHealthMetrics, EvidenceHealthMovementAvailability,
    EvidenceHealthQuality, EvidenceHealthReport, EvidenceHealthRisk,
};
use super::{recommended_action, render_evidence_health_markdown};

fn minimal_report(risks: Vec<EvidenceHealthRisk>) -> EvidenceHealthReport {
    EvidenceHealthReport {
        root: ".".to_string(),
        metrics: EvidenceHealthMetrics {
            seams_total: 0,
            headline_eligible_total: 0,
            weakly_gripped_total: 0,
            ungripped_total: 0,
            grip_class_counts: BTreeMap::new(),
            stage_state_counts: BTreeMap::new(),
            unknown_stage_counts: BTreeMap::new(),
            unknown_stop_reason_counts: BTreeMap::new(),
            missing_discriminators_total: 0,
            seams_with_missing_discriminators: 0,
            missing_discriminator_counts: BTreeMap::new(),
            observed_values_total: 0,
            seams_with_observed_values: 0,
            observed_value_context_counts: BTreeMap::new(),
            related_tests_total: 0,
            seams_with_related_tests: 0,
            related_test_confidence_counts: BTreeMap::new(),
            oracle_strength_counts: BTreeMap::new(),
            oracle_kind_counts: BTreeMap::new(),
            opaque_oracle_count: 0,
        },
        evidence_quality: EvidenceHealthQuality {
            canonical_gap_groups_total: 0,
            duplicate_looking_groups_total: 0,
            largest_canonical_groups: vec![],
            actionability_class_counts: BTreeMap::new(),
            static_limitation_stage_counts: BTreeMap::new(),
            static_limitation_reason_counts: BTreeMap::new(),
            static_limitation_category_counts: BTreeMap::new(),
            calibration_availability_counts: BTreeMap::new(),
            movement_availability: EvidenceHealthMovementAvailability::default(),
            top_evidence_quality_risks: risks,
        },
        calibration: EvidenceHealthCalibration::not_provided(),
        top_static_limitations: vec![],
    }
}

#[test]
fn recommended_next_steps_mentions_calibrate_for_uncalibrated_records() {
    let report = minimal_report(vec![EvidenceHealthRisk {
        kind: "uncalibrated_records".to_string(),
        count: 3,
        summary: "Evidence records do not have imported runtime calibration data.".to_string(),
    }]);
    let markdown = render_evidence_health_markdown(&report);
    assert!(markdown.contains("## Recommended Next Steps"));
    assert!(markdown.contains("ripr calibrate cargo-mutants"));
}

#[test]
fn recommended_next_steps_omitted_when_no_risks() {
    let markdown = render_evidence_health_markdown(&minimal_report(vec![]));
    assert!(!markdown.contains("## Recommended Next Steps"));
}

#[test]
fn recommended_next_steps_follow_top_static_limitations() -> Result<(), String> {
    let report = minimal_report(vec![EvidenceHealthRisk {
        kind: "missing_discriminators".to_string(),
        count: 1,
        summary: "Headline evidence still lacks concrete discriminator coverage.".to_string(),
    }]);
    let markdown = render_evidence_health_markdown(&report);
    let static_pos = markdown
        .find("## Top Static Limitations")
        .ok_or("missing static limitations section")?;
    let next_pos = markdown
        .find("## Recommended Next Steps")
        .ok_or("missing recommended next steps section")?;
    assert!(next_pos > static_pos);
    Ok(())
}

#[test]
fn recommended_action_unknown_kind_is_none() {
    assert!(recommended_action("not_a_real_risk").is_none());
}
