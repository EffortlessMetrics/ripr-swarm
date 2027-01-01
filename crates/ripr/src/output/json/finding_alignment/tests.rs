#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{
    GROUP_REASON_DECL_LITERAL, GROUP_REASON_OWNER, parse_presentation_text_declaration,
    parse_string_literal, report_for_findings, verify_command_is_missing,
};
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, ExposureClass, Finding, OracleKind, OracleStrength,
    Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence, SourceLocation,
    StageEvidence, StageState,
};
use std::path::Path;

#[test]
fn groups_const_declaration_and_adjacent_literal() -> Result<(), String> {
    let findings = vec![
        finding_at(
            "decl",
            46,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const APPLE_M3_AIR_DEVICE_LABELS_TEXT: &str =",
        ),
        finding_at(
            "literal",
            47,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            "\"apple-m3-air-cpu-neon = M3 MacBook Air Apple CPU/NEON lane\";",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "presentation text should align".to_string())?;
    assert_eq!(report.summary.raw_signals, 2);
    assert_eq!(report.summary.canonical_items, 1);
    assert_eq!(report.summary.aligned_raw_findings, 2);
    assert_eq!(report.summary.static_limitations, 1);
    let item = &report.items[0];
    assert_eq!(
        item.canonical_gap_id,
        "presentation_text::APPLE_M3_AIR_DEVICE_LABELS_TEXT"
    );
    assert_eq!(item.raw_group_size, 2);
    assert_eq!(item.group_reason, GROUP_REASON_DECL_LITERAL);
    let primary_anchor = item
        .primary_anchor
        .as_ref()
        .ok_or_else(|| "grouped item should expose a primary anchor".to_string())?;
    assert_eq!(primary_anchor.file, "./src/device_labels.rs");
    assert_eq!(primary_anchor.line, 46);
    assert_eq!(primary_anchor.kind, "exposed");
    assert_eq!(
        primary_anchor.source_id,
        "probe:src_device_labels_rs:46:decl"
    );
    assert_eq!(
        primary_anchor.reason,
        "declaration_line_for_grouped_constant"
    );
    assert_eq!(item.raw_spans.len(), 2);
    assert_eq!(item.raw_spans[0].start_line, 46);
    assert_eq!(item.raw_spans[0].end_line, 46);
    assert_eq!(item.raw_spans[1].start_line, 47);
    assert_eq!(item.raw_spans[1].end_line, 47);
    assert_eq!(item.gap_state, "static_limitation");
    assert_eq!(item.actionability, "inspect_visibility");
    let presentation_text = presentation_text_for(item)?;
    assert_eq!(
        presentation_text.text_literal.as_deref(),
        Some("apple-m3-air-cpu-neon = M3 MacBook Air Apple CPU/NEON lane")
    );
    Ok(())
}

#[test]
fn canonical_id_is_stable_across_line_movement() -> Result<(), String> {
    let before = vec![
        finding_at(
            "before-decl",
            42,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const HELP_MOVED_LABEL: &str =",
        ),
        finding_at(
            "before-literal",
            43,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            "\"Help label\";",
        ),
    ];
    let after = vec![
        finding_at(
            "after-decl",
            57,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const HELP_MOVED_LABEL: &str =",
        ),
        finding_at(
            "after-literal",
            58,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            "\"Help label\";",
        ),
    ];

    let before_report = report_for_findings(Path::new(""), &before)
        .ok_or_else(|| "before should align".to_string())?;
    let after_report = report_for_findings(Path::new(""), &after)
        .ok_or_else(|| "after should align".to_string())?;

    assert_eq!(
        before_report.items[0].canonical_gap_id,
        after_report.items[0].canonical_gap_id
    );
    assert_eq!(
        after_report.items[0].canonical_gap_id,
        "presentation_text::HELP_MOVED_LABEL"
    );
    Ok(())
}

#[test]
fn similar_text_in_different_constants_does_not_collide() -> Result<(), String> {
    let findings = vec![
        finding_at(
            "first-decl",
            31,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const APPLE_DEVICE_LABEL: &str =",
        ),
        finding_at(
            "first-literal",
            32,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            "\"Apple CPU/NEON lane\";",
        ),
        finding_at(
            "second-decl",
            35,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const APPLE_REPORT_LABEL: &str =",
        ),
        finding_at(
            "second-literal",
            36,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            "\"Apple CPU/NEON lane\";",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "presentation text should align".to_string())?;

    assert_eq!(report.summary.canonical_items, 2);
    assert_eq!(
        report.items[0].canonical_gap_id,
        "presentation_text::APPLE_DEVICE_LABEL"
    );
    assert_eq!(
        report.items[1].canonical_gap_id,
        "presentation_text::APPLE_REPORT_LABEL"
    );
    Ok(())
}

#[test]
fn string_literal_without_text_constant_does_not_create_item() {
    let findings = vec![finding_at(
        "literal",
        47,
        ExposureClass::StaticUnknown,
        ProbeFamily::StaticUnknown,
        "\"apple-m3-air-cpu-neon = M3 MacBook Air Apple CPU/NEON lane\";",
    )];

    assert!(report_for_findings(Path::new(""), &findings).is_none());
}

#[test]
fn non_presentation_string_constant_does_not_create_item() {
    let findings = vec![finding_at(
        "decl",
        12,
        ExposureClass::Exposed,
        ProbeFamily::FieldConstruction,
        "pub const CACHE_KEY: &str = \"apple-m3-air-cpu-neon\";",
    )];

    assert!(report_for_findings(Path::new(""), &findings).is_none());
}

#[test]
fn declaration_without_literal_uses_owner_identity_group() -> Result<(), String> {
    let findings = vec![finding_at(
        "decl",
        31,
        ExposureClass::Exposed,
        ProbeFamily::FieldConstruction,
        "pub const APPLE_DEVICE_LABEL: &str =",
    )];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "presentation text should align".to_string())?;

    assert_eq!(report.items[0].raw_group_size, 1);
    assert_eq!(report.items[0].group_reason, GROUP_REASON_OWNER);
    assert_eq!(
        report.items[0]
            .primary_anchor
            .as_ref()
            .map(|anchor| anchor.reason.as_str()),
        Some("constant_owner_line")
    );
    assert_eq!(report.items[0].raw_spans.len(), 1);
    assert!(
        presentation_text_for(&report.items[0])?
            .text_literal
            .is_none()
    );
    Ok(())
}

#[test]
fn visible_help_text_without_supported_observer_is_actionable() -> Result<(), String> {
    let lexical_only = related_test(
        "mentions_help_label_without_observer",
        "tests/help_labels.rs",
        17,
        OracleKind::Unknown,
        OracleStrength::None,
    );
    let findings = vec![
        finding_in_file_with_related(
            "src/help.rs",
            "decl",
            18,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const HELP_DEVICE_LABEL: &str =",
            vec![lexical_only],
        ),
        finding_in_file(
            "src/help.rs",
            "literal",
            19,
            ExposureClass::WeaklyExposed,
            ProbeFamily::StaticUnknown,
            "\"Device label\";",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "visible help text should align".to_string())?;
    let item = &report.items[0];

    assert_eq!(report.summary.actionable_gaps, 1);
    assert_eq!(report.summary.repair_route_coverage, 1);
    assert_eq!(report.summary.actionable_items_without_repair_route, 0);
    assert_eq!(report.summary.static_limitations, 0);
    assert_eq!(item.canonical_item_kind, "gap");
    assert_eq!(item.gap_state, "actionable");
    assert_eq!(item.actionability, "add_output_observer");
    let repair_route = repair_route_for_item(item)?;
    assert_eq!(repair_route.repair_kind, "output_observer");
    assert_eq!(repair_route.target_test_type, "help_output_snapshot");
    assert_eq!(
        repair_route.suggested_assertion,
        "Assert CLI help output includes the HELP_DEVICE_LABEL text."
    );
    let presentation_text = presentation_text_for(item)?;
    assert_eq!(presentation_text.visibility, "user_visible");
    assert_eq!(presentation_text.observer, "none");
    assert_eq!(presentation_text.recommended_observer, "cli_help_output");
    assert_eq!(
        item.recommended_repair,
        "Add or update a help-output snapshot assertion for HELP_DEVICE_LABEL."
    );
    assert_eq!(presentation_text.repair_kind, "output_observer");
    assert_eq!(presentation_text.target_test_type, "help_output_snapshot");
    assert_eq!(
        presentation_text.suggested_assertion,
        "Assert CLI help output includes the HELP_DEVICE_LABEL text."
    );
    assert!(item.related_test.is_none());
    assert!(!item.recommended_repair.contains("mutation"));
    Ok(())
}

#[test]
fn config_policy_route_coverage_requires_top_level_structured_route() {
    let finding = finding_in_file(
        "src/policy_report.rs",
        "decl",
        22,
        ExposureClass::Exposed,
        ProbeFamily::FieldConstruction,
        "pub const REPORT_POLICY_LABEL: &str =",
    );
    let classification = super::actionable_config_policy_classification(
        super::ConfigPolicySink {
            role: "rendered_policy_label",
            repair_target: "report-render or golden-output test",
            description: "rendered report output",
            actionability: "add_output_observer",
            repair_kind: "output_observer",
            target_test_type: "report_render_or_golden",
            assertion_subject: "the rendered report output",
        },
        "REPORT_POLICY_LABEL",
    );
    let mut item = super::config_policy_item(
        "REPORT_POLICY_LABEL",
        vec![super::raw_finding_for(Path::new(""), &finding)],
        classification,
    );
    item.repair_route = None;

    let counts = super::config_policy_counts(&[&item]);

    assert_eq!(counts.actionable_output_observer, 1);
    assert_eq!(counts.repair_route_coverage, 0);
    assert_eq!(counts.verify_command_coverage, 1);
    assert!(!super::item_has_repair_route(&item));
}

#[test]
fn config_policy_verify_coverage_rejects_unknown_sentinel() {
    let finding = finding_in_file(
        "src/policy_report.rs",
        "decl",
        22,
        ExposureClass::Exposed,
        ProbeFamily::FieldConstruction,
        "pub const REPORT_POLICY_LABEL: &str =",
    );
    let classification = super::actionable_config_policy_classification(
        super::ConfigPolicySink {
            role: "rendered_policy_label",
            repair_target: "report-render or golden-output test",
            description: "rendered report output",
            actionability: "add_output_observer",
            repair_kind: "output_observer",
            target_test_type: "report_render_or_golden",
            assertion_subject: "the rendered report output",
        },
        "REPORT_POLICY_LABEL",
    );
    let mut item = super::config_policy_item(
        "REPORT_POLICY_LABEL",
        vec![super::raw_finding_for(Path::new(""), &finding)],
        classification,
    );
    item.verify_command = "verify_command_unknown".to_string();

    let counts = super::config_policy_counts(&[&item]);

    assert_eq!(counts.actionable_output_observer, 1);
    assert_eq!(counts.repair_route_coverage, 1);
    assert_eq!(counts.verify_command_coverage, 0);
    assert!(!super::item_has_verify_command(&item));
}

#[test]
fn visible_report_text_with_golden_observer_is_already_observed() -> Result<(), String> {
    let golden = related_test(
        "report_golden_observes_label",
        "tests/golden/report_output.rs",
        22,
        OracleKind::Snapshot,
        OracleStrength::Strong,
    );
    let findings = vec![
        finding_in_file_with_related(
            "src/report.rs",
            "decl",
            27,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const REPORT_DEVICE_LABEL: &str =",
            vec![golden],
        ),
        finding_in_file(
            "src/report.rs",
            "literal",
            28,
            ExposureClass::Exposed,
            ProbeFamily::StaticUnknown,
            "\"Report label\";",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "visible report text should align".to_string())?;
    let item = &report.items[0];

    assert_eq!(report.summary.already_observed, 1);
    assert_eq!(report.summary.actionable_gaps, 0);
    assert_eq!(item.canonical_item_kind, "observed");
    assert_eq!(item.gap_state, "already_observed");
    assert_eq!(item.actionability, "already_observed");
    let presentation_text = presentation_text_for(item)?;
    assert_eq!(presentation_text.visibility, "user_visible");
    assert_eq!(presentation_text.observer, "golden");
    assert_eq!(presentation_text.actionability, "already_observed");
    assert_eq!(presentation_text.repair_kind, "no_action");
    assert_eq!(presentation_text.target_test_type, "golden");
    assert_eq!(
        presentation_text.suggested_assertion,
        "Existing golden observer already covers the rendered report output."
    );
    assert_eq!(
        item.related_test.as_ref().map(|test| test.name.as_str()),
        Some("report_golden_observes_label")
    );
    assert_eq!(item.recommended_repair, "No new RIPR action.");
    Ok(())
}

#[test]
fn internal_only_label_is_no_action() -> Result<(), String> {
    let findings = vec![
        finding_in_file(
            "src/proof_lanes.rs",
            "decl",
            12,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const INTERNAL_PROOF_LANE_LABEL: &str =",
        ),
        finding_in_file(
            "src/proof_lanes.rs",
            "literal",
            13,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            "\"internal proof lane\";",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "internal label should align".to_string())?;
    let item = &report.items[0];

    assert_eq!(report.summary.internal_no_action, 1);
    assert_eq!(report.summary.static_limitations, 0);
    assert_eq!(item.canonical_item_kind, "no_action");
    assert_eq!(item.gap_state, "internal_only");
    assert_eq!(item.actionability, "no_action");
    let presentation_text = presentation_text_for(item)?;
    assert_eq!(presentation_text.visibility, "internal_only");
    assert_eq!(presentation_text.observer, "none");
    assert_eq!(presentation_text.actionability, "no_action_internal");
    assert_eq!(presentation_text.repair_kind, "no_action");
    assert_eq!(presentation_text.target_test_type, "none");
    assert_eq!(
        presentation_text.suggested_assertion,
        "No user-facing assertion is recommended for this internal label."
    );
    assert!(item.static_limitations.is_empty());
    Ok(())
}

#[test]
fn help_named_text_without_supported_sink_stays_visibility_unknown() -> Result<(), String> {
    let findings = vec![finding_in_file(
        "src/opaque.rs",
        "decl",
        33,
        ExposureClass::Exposed,
        ProbeFamily::FieldConstruction,
        "pub const HELP_DEVICE_LABEL: &str = \"Device label\";",
    )];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "opaque help label should align".to_string())?;
    let item = &report.items[0];

    assert_eq!(report.summary.static_limitations, 1);
    assert_eq!(item.gap_state, "static_limitation");
    assert_eq!(item.actionability, "inspect_visibility");
    let presentation_text = presentation_text_for(item)?;
    assert_eq!(presentation_text.visibility, "unknown");
    assert_eq!(presentation_text.observer, "unknown");
    assert_eq!(presentation_text.repair_kind, "inspect_visibility");
    assert_eq!(presentation_text.target_test_type, "unknown");
    assert_eq!(
        presentation_text.suggested_assertion,
        "Trace the constant to a supported output sink before adding or updating tests."
    );
    assert_eq!(
        item.static_limitations
            .first()
            .map(|limitation| limitation.category.as_str()),
        Some("presentation_text_visibility_unknown")
    );
    assert_eq!(
        item.static_limitations
            .first()
            .map(|limitation| limitation.repair_route.as_str()),
        Some("trace_string_constant_to_output_or_snapshot_test")
    );
    assert_eq!(
        item.static_limitations
            .first()
            .map(|limitation| limitation.user_actionability.as_str()),
        Some("unknown_until_visibility_known")
    );
    Ok(())
}

#[test]
fn internal_policy_metadata_is_no_action() -> Result<(), String> {
    let findings = vec![
        finding_in_file(
            "src/policy.rs",
            "decl",
            14,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const INTERNAL_POLICY_LABEL: &str =",
        ),
        finding_in_file(
            "src/policy.rs",
            "literal",
            15,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            "\"internal policy label\";",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "internal policy constant should align".to_string())?;
    let item = &report.items[0];
    let config_policy = config_policy_for(item)?;

    assert_eq!(report.summary.canonical_items, 1);
    assert_eq!(report.summary.internal_no_action, 1);
    assert_eq!(report.summary.config_policy_constant_total, 1);
    assert_eq!(report.summary.config_policy_internal_only, 1);
    assert_eq!(report.summary.config_policy_duplicate_groups, 0);
    assert_eq!(
        item.canonical_gap_id,
        "config_or_policy_constant::INTERNAL_POLICY_LABEL"
    );
    assert_eq!(
        item.primary_anchor
            .as_ref()
            .map(|anchor| (anchor.line, anchor.reason.as_str())),
        Some((14, "declaration_line_for_grouped_constant"))
    );
    assert_eq!(item.raw_spans.len(), 2);
    assert_eq!(item.group_reason, GROUP_REASON_DECL_LITERAL);
    assert_eq!(item.raw_group_size, 2);
    assert_eq!(item.gap_state, "internal_only");
    assert_eq!(item.actionability, "no_action_internal");
    assert_eq!(config_policy.role, "internal_policy_metadata");
    assert_eq!(config_policy.visibility, "internal_only");
    assert_eq!(config_policy.repair_kind, "no_action");
    assert!(item.presentation_text.is_none());
    Ok(())
}

#[test]
fn rendered_policy_label_without_observer_is_actionable() -> Result<(), String> {
    let findings = vec![
        finding_in_file(
            "src/report_config.rs",
            "decl",
            22,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const REPORT_POLICY_LABEL: &str =",
        ),
        finding_in_file(
            "src/report_config.rs",
            "literal",
            23,
            ExposureClass::WeaklyExposed,
            ProbeFamily::StaticUnknown,
            "\"Policy label\";",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "rendered policy label should align".to_string())?;
    let item = &report.items[0];
    let config_policy = config_policy_for(item)?;

    assert_eq!(report.summary.actionable_gaps, 1);
    assert_eq!(report.summary.repair_route_coverage, 1);
    assert_eq!(report.summary.actionable_items_without_repair_route, 0);
    assert_eq!(report.summary.verify_command_coverage, 1);
    assert_eq!(report.summary.actionable_items_without_verify_command, 0);
    assert_eq!(report.summary.config_policy_user_visible, 1);
    assert_eq!(report.summary.config_policy_unobserved, 1);
    assert_eq!(report.summary.config_policy_actionable_output_observer, 1);
    assert_eq!(report.summary.config_policy_repair_route_coverage, 1);
    assert_eq!(report.summary.config_policy_verify_command_coverage, 1);
    assert_eq!(item.canonical_item_kind, "gap");
    assert_eq!(item.gap_state, "actionable");
    assert_eq!(item.actionability, "add_output_observer");
    let repair_route = repair_route_for_item(item)?;
    assert_eq!(repair_route.repair_kind, "output_observer");
    assert_eq!(repair_route.target_test_type, "report_render_or_golden");
    assert_eq!(
        repair_route.suggested_assertion,
        "Assert the rendered report output includes the REPORT_POLICY_LABEL value or selected behavior."
    );
    assert_eq!(config_policy.role, "rendered_policy_label");
    assert_eq!(config_policy.visibility, "user_visible");
    assert_eq!(config_policy.observer, "none");
    assert_eq!(config_policy.repair_kind, "output_observer");
    assert_eq!(config_policy.target_test_type, "report_render_or_golden");
    assert!(!item.recommended_repair.contains("mutation"));
    Ok(())
}

#[test]
fn behavior_selector_without_discriminator_is_actionable() -> Result<(), String> {
    let findings = vec![
        finding_in_file(
            "src/validation_selector.rs",
            "decl",
            40,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const VALIDATION_SELECTOR: &str =",
        ),
        finding_in_file(
            "src/validation_selector.rs",
            "literal",
            41,
            ExposureClass::WeaklyExposed,
            ProbeFamily::StaticUnknown,
            "\"strict\";",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "behavior selector should align".to_string())?;
    let item = &report.items[0];
    let config_policy = config_policy_for(item)?;

    assert_eq!(report.summary.raw_signals, 2);
    assert_eq!(report.summary.canonical_items, 1);
    assert_eq!(report.summary.actionable_gaps, 1);
    assert_eq!(report.summary.config_policy_user_visible, 1);
    assert_eq!(report.summary.config_policy_unobserved, 1);
    assert_eq!(
        report
            .summary
            .config_policy_actionable_behavior_discriminator,
        1
    );
    assert_eq!(report.summary.config_policy_repair_route_coverage, 1);
    assert_eq!(report.summary.config_policy_verify_command_coverage, 1);
    assert_eq!(
        item.canonical_gap_id,
        "config_or_policy_constant::VALIDATION_SELECTOR"
    );
    assert_eq!(item.group_reason, GROUP_REASON_DECL_LITERAL);
    assert_eq!(item.raw_group_size, 2);
    assert_eq!(item.canonical_item_kind, "gap");
    assert_eq!(item.gap_state, "actionable");
    assert_eq!(item.actionability, "add_behavior_discriminator");
    let repair_route = repair_route_for_item(item)?;
    assert_eq!(repair_route.repair_kind, "behavior_discriminator");
    assert_eq!(repair_route.target_test_type, "validation_behavior");
    assert_eq!(
        repair_route.suggested_assertion,
        "Assert the selected behavior includes the VALIDATION_SELECTOR value or selected behavior."
    );
    assert_eq!(config_policy.role, "behavior_selector");
    assert_eq!(config_policy.visibility, "user_visible");
    assert_eq!(config_policy.observer, "none");
    assert_eq!(config_policy.actionability, "add_behavior_discriminator");
    assert_eq!(config_policy.repair_kind, "behavior_discriminator");
    assert_eq!(config_policy.target_test_type, "validation_behavior");
    assert!(!item.recommended_repair.contains("mutation"));
    Ok(())
}

#[test]
fn behavior_selector_with_discriminator_is_already_observed() -> Result<(), String> {
    let validation_observer = related_test(
        "validation_behavior_selects_strict_mode",
        "tests/validation_behavior.rs",
        28,
        OracleKind::RelationalCheck,
        OracleStrength::Strong,
    );
    let findings = vec![
        finding_in_file_with_related(
            "src/validation_selector.rs",
            "decl",
            52,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const ROUTING_SELECTOR: &str =",
            vec![validation_observer],
        ),
        finding_in_file(
            "src/validation_selector.rs",
            "literal",
            53,
            ExposureClass::Exposed,
            ProbeFamily::StaticUnknown,
            "\"strict\";",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "observed behavior selector should align".to_string())?;
    let item = &report.items[0];
    let config_policy = config_policy_for(item)?;

    assert_eq!(report.summary.raw_signals, 2);
    assert_eq!(report.summary.canonical_items, 1);
    assert_eq!(report.summary.actionable_gaps, 0);
    assert_eq!(report.summary.already_observed, 1);
    assert_eq!(report.summary.config_policy_user_visible, 1);
    assert_eq!(report.summary.config_policy_observed, 1);
    assert_eq!(report.summary.config_policy_no_action, 1);
    assert_eq!(item.canonical_item_kind, "observed");
    assert_eq!(item.gap_state, "already_observed");
    assert_eq!(item.actionability, "already_observed");
    assert!(item.repair_route.is_none());
    assert_eq!(config_policy.role, "behavior_selector");
    assert_eq!(config_policy.visibility, "user_visible");
    assert_eq!(config_policy.observer, "validation_behavior");
    assert_eq!(config_policy.actionability, "already_observed");
    assert_eq!(config_policy.repair_kind, "no_action");
    assert_eq!(config_policy.target_test_type, "validation_behavior");
    assert_eq!(
        item.related_test.as_ref().map(|test| test.name.as_str()),
        Some("validation_behavior_selects_strict_mode")
    );
    Ok(())
}

#[test]
fn actionable_canonical_items_require_repair_routes() -> Result<(), String> {
    let findings = vec![
        finding_in_file(
            "src/help.rs",
            "help-decl",
            18,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const HELP_DEVICE_LABEL: &str =",
        ),
        finding_in_file(
            "src/help.rs",
            "help-literal",
            19,
            ExposureClass::WeaklyExposed,
            ProbeFamily::StaticUnknown,
            "\"Device label\";",
        ),
        finding_in_file(
            "src/validation.rs",
            "validation-decl",
            40,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const VALIDATION_THRESHOLD: i32 = 7;",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "actionable items should align".to_string())?;

    assert_eq!(report.summary.actionable_gaps, 2);
    assert_eq!(report.summary.repair_route_coverage, 2);
    assert_eq!(report.summary.actionable_items_without_repair_route, 0);
    assert_eq!(report.summary.verify_command_coverage, 2);
    assert_eq!(report.summary.actionable_items_without_verify_command, 0);
    for item in report
        .items
        .iter()
        .filter(|item| item.gap_state == "actionable")
    {
        let repair_route = repair_route_for_item(item)?;
        assert_ne!(repair_route.repair_kind, "unknown");
        assert_ne!(repair_route.target_test_type, "unknown");
        assert!(!repair_route.suggested_assertion.trim().is_empty());
        assert!(!verify_command_is_missing(&item.verify_command));
        assert!(!item.recommended_repair.contains("mutation"));
    }

    Ok(())
}

#[test]
fn schema_label_with_golden_observer_is_already_observed() -> Result<(), String> {
    let golden = related_test(
        "schema_render_golden_observes_field",
        "tests/golden/schema_output.rs",
        31,
        OracleKind::Snapshot,
        OracleStrength::Strong,
    );
    let findings = vec![
        finding_in_file_with_related(
            "src/schema.rs",
            "decl",
            31,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const SCHEMA_POLICY_FIELD: &str =",
            vec![golden],
        ),
        finding_in_file(
            "src/schema.rs",
            "literal",
            32,
            ExposureClass::Exposed,
            ProbeFamily::StaticUnknown,
            "\"policy\";",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "schema policy field should align".to_string())?;
    let item = &report.items[0];
    let config_policy = config_policy_for(item)?;

    assert_eq!(report.summary.already_observed, 1);
    assert_eq!(report.summary.config_policy_observed, 1);
    assert_eq!(report.summary.config_policy_no_action, 1);
    assert_eq!(item.canonical_item_kind, "observed");
    assert_eq!(item.gap_state, "already_observed");
    assert_eq!(config_policy.role, "schema_field_label");
    assert_eq!(config_policy.visibility, "user_visible");
    assert_eq!(config_policy.observer, "golden");
    assert_eq!(config_policy.repair_kind, "no_action");
    assert_eq!(
        item.related_test.as_ref().map(|test| test.name.as_str()),
        Some("schema_render_golden_observes_field")
    );
    Ok(())
}

#[test]
fn cross_file_config_flow_stays_named_limitation() -> Result<(), String> {
    let findings = vec![
        finding_in_file(
            "src/config_labels.rs",
            "decl",
            44,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const CONFIG_TABLE_LABEL: &str =",
        ),
        finding_in_file(
            "src/config_labels.rs",
            "literal",
            45,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            "\"Config table label\";",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "config flow unknown should align".to_string())?;
    let item = &report.items[0];
    let config_policy = config_policy_for(item)?;

    assert_eq!(report.summary.static_limitations, 1);
    assert_eq!(report.summary.config_policy_flow_unknown, 1);
    assert_eq!(report.summary.config_policy_observer_unknown, 1);
    assert_eq!(report.summary.config_policy_static_limitations, 1);
    assert_eq!(item.gap_state, "static_limitation");
    assert_eq!(item.actionability, "inspect_config_flow");
    assert_eq!(config_policy.visibility, "unknown");
    assert_eq!(config_policy.observer, "unknown");
    assert_eq!(
        item.static_limitations
            .first()
            .map(|limitation| limitation.category.as_str()),
        Some("config_policy_flow_unknown")
    );
    assert_eq!(
        item.static_limitations
            .first()
            .map(|limitation| limitation.repair_route.as_str()),
        Some("trace_constant_to_output_schema_validation_or_behavior_sink")
    );
    assert_eq!(
        item.static_limitations
            .first()
            .map(|limitation| limitation.user_actionability.as_str()),
        Some("unknown_until_config_flow_known")
    );
    Ok(())
}

#[test]
fn opaque_config_lookup_stays_named_limitation() -> Result<(), String> {
    let findings = vec![
        finding_in_file(
            "src/config_registry.rs",
            "decl",
            58,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const OPAQUE_CONFIG_LABEL: &str =",
        ),
        finding_in_file(
            "src/config_registry.rs",
            "literal",
            59,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            "\"Opaque label\";",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "opaque config lookup should align".to_string())?;
    let item = &report.items[0];
    let config_policy = config_policy_for(item)?;

    assert_eq!(report.summary.static_limitations, 1);
    assert_eq!(item.gap_state, "static_limitation");
    assert_eq!(config_policy.visibility, "unknown");
    assert_eq!(config_policy.repair_kind, "inspect_config_flow");
    assert_eq!(
        item.static_limitations
            .first()
            .map(|limitation| limitation.category.as_str()),
        Some("opaque_config_lookup")
    );
    assert_eq!(
        item.static_limitations
            .first()
            .map(|limitation| limitation.repair_route.as_str()),
        Some("add_fixture_backed_support_for_opaque_config_lookup")
    );
    assert_eq!(
        item.static_limitations
            .first()
            .map(|limitation| limitation.user_actionability.as_str()),
        Some("unknown_until_lookup_supported")
    );
    assert!(!item.recommended_repair.contains("mutation"));
    Ok(())
}

#[test]
fn opaque_report_helper_names_without_supported_lookup_signal_stay_limited() -> Result<(), String> {
    let findings = vec![
        finding_in_file(
            "src/report_lookup.rs",
            "decl",
            62,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const OPAQUE_REPORT_LABEL: &str =",
        ),
        finding_in_file(
            "src/report_lookup.rs",
            "literal",
            63,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            "\"Opaque report label\";",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "opaque helper name guard should align".to_string())?;
    let item = &report.items[0];
    let config_policy = config_policy_for(item)?;

    assert_eq!(report.summary.actionable_gaps, 0);
    assert_eq!(report.summary.static_limitations, 1);
    assert_eq!(report.summary.config_policy_actionable_output_observer, 0);
    assert_eq!(report.summary.config_policy_static_limitations, 1);
    assert_eq!(item.canonical_item_kind, "limitation");
    assert_eq!(item.gap_state, "static_limitation");
    assert_eq!(
        item.why,
        "The name or path suggests a config lookup. RIPR could not establish a lookup path for the changed constant."
    );
    assert!(item.repair_route.is_none());
    assert_eq!(config_policy.visibility, "unknown");
    assert_eq!(
        item.static_limitations
            .first()
            .map(|limitation| limitation.category.as_str()),
        Some("opaque_config_lookup")
    );
    Ok(())
}

#[test]
fn fixture_backed_opaque_report_lookup_with_supported_signal_becomes_actionable()
-> Result<(), String> {
    let findings = vec![
        finding_in_file(
            "src/report_lookup.rs",
            "decl",
            62,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const OPAQUE_REPORT_LABEL: &str =",
        ),
        finding_in_file(
            "src/report_lookup.rs",
            "literal",
            63,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            "\"Opaque report label\";",
        ),
        finding_in_file(
            "src/report_lookup.rs",
            "sink",
            64,
            ExposureClass::Exposed,
            ProbeFamily::SideEffect,
            "render_report(lookup_report_label(OPAQUE_REPORT_LABEL));",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "fixture-backed opaque lookup should align".to_string())?;
    let item = &report.items[0];
    let config_policy = config_policy_for(item)?;
    let repair_route = repair_route_for_item(item)?;

    assert_eq!(report.summary.actionable_gaps, 1);
    assert_eq!(report.summary.static_limitations, 0);
    assert_eq!(report.summary.config_policy_actionable_output_observer, 1);
    assert_eq!(report.summary.config_policy_static_limitations, 0);
    assert_eq!(item.canonical_item_kind, "gap");
    assert_eq!(item.gap_state, "actionable");
    assert_eq!(item.actionability, "add_output_observer");
    assert_eq!(item.raw_group_size, 3);
    assert!(item.static_limitations.is_empty());
    assert_eq!(config_policy.role, "rendered_policy_label");
    assert_eq!(config_policy.visibility, "user_visible");
    assert_eq!(config_policy.observer, "none");
    assert_eq!(config_policy.repair_kind, "output_observer");
    assert_eq!(repair_route.repair_kind, "output_observer");
    assert_eq!(repair_route.target_test_type, "report_render_or_golden");
    Ok(())
}

#[test]
fn fixture_backed_opaque_report_lookup_can_be_observed() -> Result<(), String> {
    let golden = related_test(
        "opaque_lookup_report_golden_observes_label",
        "tests/report_lookup_golden.rs",
        21,
        OracleKind::ExactValue,
        OracleStrength::Strong,
    );
    let findings = vec![
        finding_in_file_with_related(
            "src/report_lookup.rs",
            "decl",
            62,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const OPAQUE_REPORT_LABEL: &str =",
            vec![golden],
        ),
        finding_in_file(
            "src/report_lookup.rs",
            "literal",
            63,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            "\"Opaque report label\";",
        ),
        finding_in_file(
            "src/report_lookup.rs",
            "sink",
            64,
            ExposureClass::Exposed,
            ProbeFamily::SideEffect,
            "render_report(lookup_report_label(OPAQUE_REPORT_LABEL));",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "observed opaque lookup should align".to_string())?;
    let item = &report.items[0];
    let config_policy = config_policy_for(item)?;

    assert_eq!(report.summary.already_observed, 1);
    assert_eq!(report.summary.static_limitations, 0);
    assert_eq!(report.summary.config_policy_observed, 1);
    assert_eq!(item.canonical_item_kind, "observed");
    assert_eq!(item.gap_state, "already_observed");
    assert_eq!(config_policy.visibility, "user_visible");
    assert_eq!(config_policy.observer, "golden");
    assert_eq!(
        item.related_test.as_ref().map(|test| test.name.as_str()),
        Some("opaque_lookup_report_golden_observes_label")
    );
    Ok(())
}

#[test]
fn macro_generated_config_output_stays_named_limitation() -> Result<(), String> {
    let findings = vec![
        finding_in_file(
            "src/generated_schema.rs",
            "decl",
            72,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const GENERATED_SCHEMA_LABEL: &str =",
        ),
        finding_in_file(
            "src/generated_schema.rs",
            "literal",
            73,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            "\"Generated schema label\";",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "macro-generated config output should align".to_string())?;
    let item = &report.items[0];
    let config_policy = config_policy_for(item)?;

    assert_eq!(report.summary.static_limitations, 1);
    assert_eq!(item.gap_state, "static_limitation");
    assert_eq!(config_policy.role, "schema_field_label");
    assert_eq!(config_policy.visibility, "unknown");
    assert_eq!(
        item.static_limitations
            .first()
            .map(|limitation| limitation.category.as_str()),
        Some("macro_generated_config_output")
    );
    assert_eq!(
        item.static_limitations
            .first()
            .map(|limitation| limitation.repair_route.as_str()),
        Some("add_fixture_backed_support_for_generated_config_schema_output")
    );
    Ok(())
}

#[test]
fn dynamic_config_dispatch_stays_named_limitation() -> Result<(), String> {
    let findings = vec![
        finding_in_file(
            "src/config_dispatch.rs",
            "decl",
            86,
            ExposureClass::Exposed,
            ProbeFamily::FieldConstruction,
            "pub const DYNAMIC_CONFIG_SELECTOR: &str =",
        ),
        finding_in_file(
            "src/config_dispatch.rs",
            "literal",
            87,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            "\"dynamic\";",
        ),
    ];

    let report = report_for_findings(Path::new(""), &findings)
        .ok_or_else(|| "dynamic config dispatch should align".to_string())?;
    let item = &report.items[0];
    let config_policy = config_policy_for(item)?;

    assert_eq!(report.summary.static_limitations, 1);
    assert_eq!(item.gap_state, "static_limitation");
    assert_eq!(config_policy.role, "behavior_selector");
    assert_eq!(config_policy.visibility, "unknown");
    assert_eq!(
        item.static_limitations
            .first()
            .map(|limitation| limitation.category.as_str()),
        Some("dynamic_config_dispatch")
    );
    assert_eq!(
        item.static_limitations
            .first()
            .map(|limitation| limitation.repair_route.as_str()),
        Some("add_fixture_backed_support_for_dynamic_config_dispatch")
    );
    Ok(())
}

#[test]
fn parses_presentation_text_const_declaration() -> Result<(), String> {
    let declaration = parse_presentation_text_declaration(
        "pub const APPLE_M3_AIR_DEVICE_LABELS_TEXT: &str = \"value\";",
    )
    .ok_or_else(|| "declaration should parse".to_string())?;

    assert_eq!(declaration.constant_name, "APPLE_M3_AIR_DEVICE_LABELS_TEXT");
    assert_eq!(declaration.inline_literal.as_deref(), Some("value"));
    Ok(())
}

#[test]
fn parses_escaped_string_literal() {
    assert_eq!(
        parse_string_literal("\"Help \\\"quoted\\\" label\";").as_deref(),
        Some("Help \"quoted\" label")
    );
}

/// #14230: the item reads the file below the analysis root. A checkout
/// directory named `internal-tools` turned a config-constant limitation into
/// `no_action_internal` when `--root` was absolute, and the anchor printed the
/// absolute path; a relative `./` spelling of the root leaked into it too.
#[test]
fn checkout_location_and_root_spelling_do_not_change_an_item() -> Result<(), String> {
    let decl = "pub(crate) const OBSERVATION_SCHEMA_GENERATION: u32 = 3;";
    let item_for = |root: &str, file: &str| {
        let findings = vec![finding_in_file(
            file,
            "decl",
            1,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            decl,
        )];
        report_for_findings(Path::new(root), &findings)
            .and_then(|report| report.items.into_iter().next())
            .map(|item| {
                (
                    item.gap_state,
                    item.actionability,
                    item.primary_anchor.map(|anchor| anchor.file),
                )
            })
    };
    let relative = item_for("app", "app/src/lib.rs").ok_or("relative root should align")?;
    assert_eq!(relative.0, "static_limitation");
    assert_eq!(relative.2.as_deref(), Some("./src/lib.rs"));
    for (root, file) in [
        (
            "/work/internal-tools/app",
            "/work/internal-tools/app/src/lib.rs",
        ),
        ("./app/", "./app/src/lib.rs"),
        ("/srv/cli/proof/app", "/srv/cli/proof/app/src/lib.rs"),
    ] {
        assert_eq!(
            item_for(root, file).as_ref(),
            Some(&relative),
            "root {root}"
        );
    }
    // The file's own path below the root still decides: a constant in an
    // `internal` module stays internal-only.
    let internal = item_for("/work/app", "/work/app/src/internal/lib.rs")
        .ok_or("internal module should align")?;
    assert_eq!(internal.0, "internal_only");
    Ok(())
}

fn finding_at(
    id_suffix: &str,
    line: usize,
    class: ExposureClass,
    family: ProbeFamily,
    expression: &str,
) -> Finding {
    finding_in_file(
        "src/device_labels.rs",
        id_suffix,
        line,
        class,
        family,
        expression,
    )
}

fn finding_in_file(
    file: &str,
    id_suffix: &str,
    line: usize,
    class: ExposureClass,
    family: ProbeFamily,
    expression: &str,
) -> Finding {
    finding_in_file_with_related(file, id_suffix, line, class, family, expression, vec![])
}

fn finding_in_file_with_related(
    file: &str,
    id_suffix: &str,
    line: usize,
    class: ExposureClass,
    family: ProbeFamily,
    expression: &str,
    related_tests: Vec<RelatedTest>,
) -> Finding {
    let probe_id = format!("probe:src_device_labels_rs:{line}:{id_suffix}");
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: probe_id.clone(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId(probe_id),
            location: SourceLocation::new(file, line, 1),
            owner: None,
            family,
            delta: DeltaKind::Value,
            before: None,
            after: None,
            expression: expression.to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        },
        class,
        ripr: RiprEvidence {
            reach: stage("presentation text raw signal"),
            infect: stage("presentation text raw signal"),
            propagate: stage("presentation text raw signal"),
            reveal: RevealEvidence {
                observe: stage("presentation text raw signal"),
                discriminate: stage("presentation text raw signal"),
            },
        },
        confidence: 0.2,
        evidence: vec![],
        missing: vec![],
        flow_sinks: vec![],
        activation: ActivationEvidence::default(),
        stop_reasons: vec![],
        related_tests_matched_total: None,
        related_tests,
        recommended_next_step: None,
        language: None,
        language_status: None,
        owner_kind: None,
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
        base_line: None,
        base_file: None,
    }
}

fn related_test(
    name: &str,
    file: &str,
    line: usize,
    oracle_kind: OracleKind,
    oracle_strength: OracleStrength,
) -> RelatedTest {
    RelatedTest {
        name: name.to_string(),
        file: file.into(),
        line,
        oracle: None,
        oracle_kind,
        oracle_strength,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

fn presentation_text_for(
    item: &super::FindingAlignmentItem,
) -> Result<&super::FindingAlignmentPresentationText, String> {
    item.presentation_text
        .as_ref()
        .ok_or_else(|| "item should include presentation_text".to_string())
}

fn config_policy_for(
    item: &super::FindingAlignmentItem,
) -> Result<&super::FindingAlignmentConfigPolicy, String> {
    item.config_policy
        .as_ref()
        .ok_or_else(|| "item should include config_policy".to_string())
}

fn repair_route_for_item(
    item: &super::FindingAlignmentItem,
) -> Result<&super::FindingAlignmentRepairRoute, String> {
    item.repair_route
        .as_ref()
        .ok_or_else(|| "actionable item should include repair_route".to_string())
}

fn stage(summary: &str) -> StageEvidence {
    StageEvidence::new(StageState::Unknown, Confidence::Low, summary)
}

#[test]
fn base_deleted_findings_form_no_alignment_items() -> Result<(), String> {
    // RIPR-SPEC-0152: base-side evidence never becomes an alignment
    // item or an actionable gap; the candidate-current twin does.
    let mut deleted = finding_at(
        "del",
        1,
        ExposureClass::WeaklyExposed,
        ProbeFamily::Predicate,
        "pub const POLICY_LABEL: &str = \"x\";",
    );
    deleted.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    assert!(
        report_for_findings(Path::new(""), &[deleted]).is_none(),
        "base-side evidence forms no alignment items"
    );

    let mut current = finding_at(
        "cur",
        1,
        ExposureClass::WeaklyExposed,
        ProbeFamily::Predicate,
        "pub const POLICY_LABEL: &str = \"x\";",
    );
    current.source_currentness = crate::domain::SourceCurrentness::CandidateCurrent;
    let report = report_for_findings(Path::new(""), &[current])
        .ok_or("candidate-current finding forms an item")?;
    assert_eq!(report.summary.raw_signals, 1);
    assert!(
        !report.items.is_empty(),
        "candidate-current twin still forms its alignment item"
    );
    Ok(())
}
