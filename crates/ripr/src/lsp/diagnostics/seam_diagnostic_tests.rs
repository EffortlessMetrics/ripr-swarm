#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use crate::analysis::seams::{
    ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
};
use crate::analysis::test_grip_evidence::{
    RelatedTestGrip, RelationConfidence, RelationReason, TestGripEvidence, TestTargetEvidence,
};
use crate::domain::{
    CommandSpec, Confidence, OracleKind, OracleStrength, StageEvidence, StageState,
};
use crate::output::gap_decision_ledger::{GapAnchor, GapRepairRoute, ProjectionEligibility};
use std::collections::BTreeMap;
use std::fs;

fn stage(state: StageState) -> StageEvidence {
    StageEvidence::new(state, Confidence::Medium, "test stage")
}

fn classified(class: SeamGripClass) -> ClassifiedSeam {
    let seam = RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        42,
        88,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: Vec::new(),
        reach: stage(StageState::Yes),
        unresolved_reach_limit: None,
        activate: stage(StageState::Yes),
        propagate: stage(StageState::Yes),
        observe: stage(StageState::Yes),
        discriminate: stage(StageState::Weak),
        observed_values: Vec::new(),
        missing_discriminators: Vec::new(),
        statically_contradicted_related_tests: 0,
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
    };
    ClassifiedSeam {
        seam,
        evidence,
        class,
    }
}

fn related_grip(name: &str, file: &str, line: usize) -> std::sync::Arc<RelatedTestGrip> {
    std::sync::Arc::new(RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: name.to_string(),
        file: PathBuf::from(file),
        line,
        test_target: Some(TestTargetEvidence::fixture(name, Path::new(file), line)),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        evidence_summary: "exact value assertion".to_string(),
        relation_reason: RelationReason::DirectOwnerCall,
        relation_confidence: RelationConfidence::High,
    })
}

#[test]
fn weakly_gripped_seam_emits_warning_with_stable_code() -> Result<(), String> {
    let entry = classified(SeamGripClass::WeaklyGripped);
    let diag = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
        .ok_or_else(|| "expected diagnostic for weakly_gripped".to_string())?;
    if diag.severity != Some(DiagnosticSeverity::WARNING) {
        return Err(format!("expected WARNING, got {:?}", diag.severity));
    }
    match &diag.code {
        Some(NumberOrString::String(code)) if code == "ripr-seam-weakly-gripped" => Ok(()),
        other => Err(format!("expected ripr-seam-weakly-gripped, got {other:?}")),
    }
}

#[test]
fn ungripped_and_reachable_unrevealed_emit_warning() -> Result<(), String> {
    for class in [SeamGripClass::Ungripped, SeamGripClass::ReachableUnrevealed] {
        let entry = classified(class);
        let diag = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
            .ok_or_else(|| format!("expected diagnostic for {}", class.as_str()))?;
        if diag.severity != Some(DiagnosticSeverity::WARNING) {
            return Err(format!(
                "expected WARNING for {}, got {:?}",
                class.as_str(),
                diag.severity
            ));
        }
    }
    Ok(())
}

#[test]
fn unknown_classes_emit_information() -> Result<(), String> {
    for class in [
        SeamGripClass::ActivationUnknown,
        SeamGripClass::PropagationUnknown,
        SeamGripClass::ObservationUnknown,
        SeamGripClass::DiscriminationUnknown,
    ] {
        let entry = classified(class);
        let diag = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
            .ok_or_else(|| format!("expected diagnostic for {}", class.as_str()))?;
        if diag.severity != Some(DiagnosticSeverity::INFORMATION) {
            return Err(format!(
                "expected INFORMATION for {}, got {:?}",
                class.as_str(),
                diag.severity
            ));
        }
    }
    Ok(())
}

#[test]
fn opaque_emits_information_severity() -> Result<(), String> {
    let entry = classified(SeamGripClass::Opaque);
    let diag = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
        .ok_or_else(|| "expected diagnostic for opaque".to_string())?;
    if diag.severity != Some(DiagnosticSeverity::INFORMATION) {
        return Err(format!("expected INFORMATION, got {:?}", diag.severity));
    }
    Ok(())
}

#[test]
fn opaque_seam_message_includes_reach_witness_summary() -> Result<(), String> {
    let mut entry = classified(SeamGripClass::Opaque);
    entry.evidence.reach = StageEvidence::new(
        StageState::Opaque,
        Confidence::Low,
        "Reach unresolved (rust_integration_public_api_path_unresolved): `checks_out` (tests/checkout.rs:1) calls `checkout`".to_string(),
    );
    let message = lsp_seam_message(&entry);
    if !message.contains("`checks_out`") || !message.contains("calls `checkout`") {
        return Err(format!(
            "expected reach witness in Problems message: {message}"
        ));
    }
    Ok(())
}

#[test]
fn configured_seam_severity_can_disable_a_class() -> Result<(), String> {
    let config = crate::config::tests_only_parse("[severity.seams]\nweakly_gripped = \"off\"\n")?;
    let entry = classified(SeamGripClass::WeaklyGripped);
    let diagnostic =
        diagnostic_for_classified_seam_with_config(Path::new("/repo"), &entry, config.severity());
    if diagnostic.is_some() {
        return Err("configured off severity should suppress seam diagnostic".to_string());
    }
    Ok(())
}

#[test]
fn strongly_gripped_emits_no_diagnostic() {
    let entry = classified(SeamGripClass::StronglyGripped);
    assert!(diagnostic_for_classified_seam(Path::new("/repo"), &entry).is_none());
}

#[test]
fn intentional_and_suppressed_emit_no_diagnostic() {
    for class in [SeamGripClass::Intentional, SeamGripClass::Suppressed] {
        let entry = classified(class);
        assert!(
            diagnostic_for_classified_seam(Path::new("/repo"), &entry).is_none(),
            "{} should produce no diagnostic",
            class.as_str()
        );
    }
}

#[test]
fn diagnostic_data_field_carries_seam_id_and_grip_class() -> Result<(), String> {
    let entry = classified(SeamGripClass::WeaklyGripped);
    let diag = diagnostic_for_classified_seam(Path::new("/repo-a"), &entry)
        .ok_or_else(|| "expected diagnostic".to_string())?;
    let equivalent = diagnostic_for_classified_seam(Path::new("/repo-b"), &entry)
        .ok_or_else(|| "expected equivalent diagnostic".to_string())?;
    let data = diag
        .data
        .as_ref()
        .ok_or_else(|| "missing data".to_string())?;
    let seam_id = data
        .get("seam_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing seam_id".to_string())?;
    if seam_id != entry.seam.id().as_str() {
        return Err(format!("seam_id mismatch: {seam_id}"));
    }
    let grip_class = data
        .get("grip_class")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing grip_class".to_string())?;
    if grip_class != "weakly_gripped" {
        return Err(format!("grip_class mismatch: {grip_class}"));
    }
    assert_eq!(
        data["diagnostic_id"],
        equivalent
            .data
            .as_ref()
            .ok_or_else(|| "missing equivalent data".to_string())?["diagnostic_id"]
    );
    Ok(())
}

#[test]
fn gap_record_diagnostic_carries_shared_repair_payload() -> Result<(), String> {
    let record = gap_record(true);
    let (_, diagnostic) = diagnostic_for_gap_record(
        Path::new("/repo"),
        Path::new("/repo/target/ripr/reports/gap-decision-ledger.json"),
        &record,
    )
    .ok_or_else(|| "expected gap diagnostic".to_string())?;

    if diagnostic.severity != Some(DiagnosticSeverity::WARNING) {
        return Err(format!(
            "expected warning severity, got {:?}",
            diagnostic.severity
        ));
    }
    match &diagnostic.code {
        Some(NumberOrString::String(code)) if code == "ripr-gap-MissingBoundaryAssertion" => {}
        other => return Err(format!("unexpected diagnostic code: {other:?}")),
    }
    // #10695: plain words in the Problems panel; the CamelCase kind and
    // route stay in the code and `data` payload asserted below.
    if !diagnostic
        .message
        .starts_with("Missing boundary assertion: amount >= threshold.")
        || !diagnostic.message.contains("Suggested check:")
        || diagnostic.message.contains("AddBoundaryAssertion")
        || diagnostic.message.contains("MissingBoundaryAssertion")
        || diagnostic.message.contains("confidence")
    {
        return Err(format!(
            "unexpected gap diagnostic message: {}",
            diagnostic.message
        ));
    }
    let data = diagnostic
        .data
        .as_ref()
        .ok_or_else(|| "missing diagnostic data".to_string())?;
    assert_eq!(data["source"], "gap_decision_ledger");
    assert_eq!(data["gap_id"], "gap:pr:pricing:threshold-boundary");
    assert_eq!(data["gap_kind"], "MissingBoundaryAssertion");
    assert_eq!(data["repair_route"]["route_kind"], "AddBoundaryAssertion");
    assert_eq!(
        data["verification_commands"][0],
        "cargo xtask fixtures boundary_gap"
    );
    let related = diagnostic
        .related_information
        .as_ref()
        .ok_or_else(|| "expected gap related information".to_string())?;
    assert_eq!(related.len(), 1);
    assert_eq!(
        related[0].location.uri.as_str(),
        "file:///repo/tests/pricing.rs"
    );
    assert_eq!(related[0].location.range.start.line, 32);
    assert_eq!(related[0].message, "Related test `discount_threshold`");
    Ok(())
}

#[test]
fn gap_record_diagnostic_omits_unsafe_related_paths() -> Result<(), String> {
    let mut record = gap_record(true);
    if let Some(route) = record.repair_route.as_mut() {
        route.target_file = Some("../outside.rs".to_string());
        route.related_test = Some("../outside.rs::escaped".to_string());
    }
    let (_, diagnostic) = diagnostic_for_gap_record(
        Path::new("/repo"),
        Path::new("/repo/target/ripr/reports/gap-decision-ledger.json"),
        &record,
    )
    .ok_or_else(|| "expected gap diagnostic".to_string())?;
    if diagnostic.related_information.is_some() {
        return Err(format!(
            "unsafe related paths must not become relatedInformation: {:?}",
            diagnostic.related_information
        ));
    }
    Ok(())
}

#[test]
fn gap_record_diagnostic_treats_module_related_test_as_a_name() -> Result<(), String> {
    let mut record = gap_record(true);
    if let Some(route) = record.repair_route.as_mut() {
        route.related_test = Some("pricing::discount_threshold".to_string());
        route.target_file = Some("tests/pricing.rs".to_string());
        route.target_line = Some(33);
    }
    let (_, diagnostic) = diagnostic_for_gap_record(
        Path::new("/repo"),
        Path::new("/repo/target/ripr/reports/gap-decision-ledger.json"),
        &record,
    )
    .ok_or_else(|| "expected gap diagnostic".to_string())?;
    let related = diagnostic
        .related_information
        .as_ref()
        .ok_or_else(|| "expected gap related information".to_string())?;
    assert_eq!(related.len(), 1);
    assert_eq!(
        related[0].location.uri.as_str(),
        "file:///repo/tests/pricing.rs"
    );
    assert_eq!(related[0].location.range.start.line, 32);
    assert_eq!(
        related[0].message,
        "Related test `pricing::discount_threshold`"
    );
    Ok(())
}

#[test]
fn gap_record_diagnostic_emits_distinct_target_when_related_test_file_differs() -> Result<(), String>
{
    let mut record = gap_record(true);
    if let Some(route) = record.repair_route.as_mut() {
        route.related_test = Some("tests/observer.rs::observes".to_string());
        route.target_file = Some("tests/pricing.rs".to_string());
        route.target_line = Some(33);
    }
    let (_, diagnostic) = diagnostic_for_gap_record(
        Path::new("/repo"),
        Path::new("/repo/target/ripr/reports/gap-decision-ledger.json"),
        &record,
    )
    .ok_or_else(|| "expected gap diagnostic".to_string())?;
    let related = diagnostic
        .related_information
        .as_ref()
        .ok_or_else(|| "expected gap related information".to_string())?;
    assert_eq!(related.len(), 2);
    assert_eq!(
        related[0].location.uri.as_str(),
        "file:///repo/tests/observer.rs"
    );
    assert_eq!(related[0].location.range.start.line, 0);
    assert_eq!(related[0].message, "Related test `observes`");
    assert_eq!(
        related[1].location.uri.as_str(),
        "file:///repo/tests/pricing.rs"
    );
    assert_eq!(related[1].location.range.start.line, 32);
    assert_eq!(related[1].message, "Repair target");
    Ok(())
}

#[test]
fn seam_diagnostic_attaches_related_test_information() -> Result<(), String> {
    let mut entry = classified(SeamGripClass::WeaklyGripped);
    entry.evidence.related_tests = vec![related_grip(
        "below_threshold_has_no_discount",
        "tests/pricing.rs",
        12,
    )];
    let diagnostic = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
        .ok_or_else(|| "expected seam diagnostic".to_string())?;
    let related = diagnostic
        .related_information
        .as_ref()
        .ok_or_else(|| "expected seam related information".to_string())?;
    assert_eq!(related.len(), 1);
    assert_eq!(
        related[0].location.uri.as_str(),
        "file:///repo/tests/pricing.rs"
    );
    assert_eq!(related[0].location.range.start.line, 11);
    assert_eq!(
        related[0].message,
        "Related test `below_threshold_has_no_discount` has strong exact value oracle"
    );
    Ok(())
}

#[test]
fn seam_diagnostic_oracle_wording_distinguishes_ungraded_assertions() -> Result<(), String> {
    for (kind, strength, expected) in [
        (
            OracleKind::ExactValue,
            OracleStrength::Unknown,
            "exact value oracle, not graded against this probe",
        ),
        (
            OracleKind::Unknown,
            OracleStrength::Unknown,
            "an unclassified oracle, not graded against this probe",
        ),
        (
            OracleKind::ExactValue,
            OracleStrength::Strong,
            "strong exact value oracle",
        ),
    ] {
        let mut entry = classified(SeamGripClass::WeaklyGripped);
        let mut grip = related_grip("observes_price", "tests/pricing.rs", 12);
        let test = std::sync::Arc::make_mut(&mut grip);
        test.oracle_kind = kind;
        test.oracle_strength = strength;
        entry.evidence.related_tests = vec![grip];
        let diagnostic = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
            .ok_or_else(|| "expected seam diagnostic".to_string())?;
        let rows = diagnostic
            .related_information
            .as_ref()
            .ok_or_else(|| "expected related information".to_string())?;
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].location.uri.as_str(),
            "file:///repo/tests/pricing.rs"
        );
        assert_eq!(rows[0].location.range.start.line, 11);
        assert_eq!(
            rows[0].message,
            format!("Related test `observes_price` has {expected}")
        );
    }
    Ok(())
}

#[test]
fn seam_diagnostic_omits_out_of_root_related_tests_and_keeps_in_root_rows() -> Result<(), String> {
    let mut entry = classified(SeamGripClass::WeaklyGripped);
    entry.evidence.related_tests = vec![
        related_grip("escaped", "../outside.rs", 4),
        related_grip("kept", "tests/pricing.rs", 12),
    ];
    let diagnostic = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
        .ok_or_else(|| "expected seam diagnostic".to_string())?;
    let related = diagnostic
        .related_information
        .as_ref()
        .ok_or_else(|| "expected in-root related information".to_string())?;
    assert_eq!(related.len(), 1);
    assert_eq!(
        related[0].message,
        "Related test `kept` has strong exact value oracle"
    );
    assert_eq!(
        related[0].location.uri.as_str(),
        "file:///repo/tests/pricing.rs"
    );
    Ok(())
}

#[test]
fn seam_diagnostic_caps_related_information_like_hover() -> Result<(), String> {
    let mut entry = classified(SeamGripClass::WeaklyGripped);
    entry.evidence.related_tests = (1..=6)
        .map(|index| related_grip(&format!("case_{index}"), "tests/pricing.rs", index * 10))
        .collect();
    let diagnostic = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
        .ok_or_else(|| "expected seam diagnostic".to_string())?;
    let related = diagnostic
        .related_information
        .as_ref()
        .ok_or_else(|| "expected seam related information".to_string())?;
    assert_eq!(related.len(), MAX_SEAM_RELATED_TEST_ROWS);
    assert!(
        related
            .iter()
            .all(|row| row.message.contains("Related test `case_")),
        "expected retained rows to keep the finding-family related-test prefix: {related:?}"
    );
    assert!(
        !related.iter().any(|row| row.message.contains("`case_6`")),
        "the sixth related test must stay off the diagnostic: {related:?}"
    );
    Ok(())
}

#[test]
fn gap_record_diagnostic_requires_projection_eligibility_and_anchor() {
    let mut record = gap_record(false);
    assert!(
        diagnostic_for_gap_record(Path::new("/repo"), Path::new("ledger.json"), &record).is_none()
    );

    record.projection_eligibility.insert(
        "lsp_diagnostic".to_string(),
        ProjectionEligibility {
            eligible: true,
            reason: "local_file_scope".to_string(),
        },
    );
    record.anchor = None;
    assert!(
        diagnostic_for_gap_record(Path::new("/repo"), Path::new("ledger.json"), &record).is_none()
    );
}

#[test]
fn gap_record_diagnostic_fails_closed_for_unregistered_kind() {
    // A registered kind on an eligible, anchored record emits a diagnostic.
    let mut record = gap_record(true);
    assert!(
        diagnostic_for_gap_record(Path::new("/repo"), Path::new("ledger.json"), &record).is_some(),
        "a registered gap kind should emit a diagnostic"
    );

    // An unregistered kind (for example from an external ledger) is not a
    // governed catalog code, so the emission site fails closed and does not
    // surface an unknown `ripr-gap-*` code.
    record.kind = "TotallyUnregisteredKind".to_string();
    assert!(
        diagnostic_for_gap_record(Path::new("/repo"), Path::new("ledger.json"), &record).is_none(),
        "an unregistered gap kind must not emit a diagnostic"
    );
}

#[test]
fn emitted_named_family_codes_keep_catalog_metadata() -> Result<(), String> {
    use crate::domain::FixInstructionState;
    use crate::lsp::diagnostic_budget::DocumentDeliveryOmission;
    use crate::lsp::diagnostic_catalog::{
        CatalogRecoveryKind, DIAGNOSTIC_ANALYSIS_FAILED_CODE, DIAGNOSTIC_ANALYSIS_PENDING_CODE,
        DIAGNOSTIC_BUDGET_OMITTED_CODE, DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE, allow_recovery,
        metadata_for, resolve,
    };

    let pending = analysis_pending_diagnostic(AnalysisPendingRecovery::SaveOrRefresh);
    let Some(NumberOrString::String(pending_code)) = pending.code.as_ref() else {
        return Err(format!(
            "pending diagnostic must emit a string code, got {:?}",
            pending.code
        ));
    };
    if pending_code != DIAGNOSTIC_ANALYSIS_PENDING_CODE {
        return Err(format!("pending code drifted: {pending_code}"));
    }
    let pending_meta = metadata_for(pending_code)
        .ok_or_else(|| "pending code must resolve to catalog metadata".to_string())?;
    if pending_meta.actionability != FixInstructionState::InspectOnly
        || !pending_meta
            .recovery_kinds
            .contains(&CatalogRecoveryKind::SelectWorkspaceRoot)
    {
        return Err("pending catalog metadata drifted".to_string());
    }
    // #17006: only a failed attempt (pending or withdrawn) carries the
    // failure code; every other recovery keeps the pending code, so a client
    // filtering by code can tell "not run yet" from "failed".
    let failed = || AnalysisPendingRecovery::AnalysisFailed {
        kind: AnalysisFailureKind::AnalysisError,
        detail: "not inside a Git work tree".to_string(),
        next_step: None,
    };
    for (label, diagnostic, expected) in [
        (
            "running",
            analysis_pending_diagnostic(AnalysisPendingRecovery::AnalysisRunning),
            DIAGNOSTIC_ANALYSIS_PENDING_CODE,
        ),
        (
            "configuration",
            analysis_pending_diagnostic(AnalysisPendingRecovery::FixConfiguration { detail: None }),
            DIAGNOSTIC_ANALYSIS_PENDING_CODE,
        ),
        (
            "root blocked",
            analysis_pending_diagnostic(AnalysisPendingRecovery::RootBlocked("refresh")),
            DIAGNOSTIC_ANALYSIS_PENDING_CODE,
        ),
        (
            "configuration withdrawal",
            analysis_pending_withdrawal_diagnostics(AnalysisPendingRecovery::FixConfiguration {
                detail: None,
            })
            .remove(0),
            DIAGNOSTIC_ANALYSIS_PENDING_CODE,
        ),
        (
            "failed",
            analysis_pending_diagnostic(failed()),
            DIAGNOSTIC_ANALYSIS_FAILED_CODE,
        ),
        (
            "failure withdrawal",
            analysis_pending_withdrawal_diagnostics(failed()).remove(0),
            DIAGNOSTIC_ANALYSIS_FAILED_CODE,
        ),
    ] {
        if diagnostic.code != Some(NumberOrString::String(expected.to_string())) {
            return Err(format!(
                "{label}: code {:?}, expected {expected}",
                diagnostic.code
            ));
        }
        if metadata_for(expected).is_none() {
            return Err(format!("{label}: {expected} must be catalogued"));
        }
    }
    if pending.data.as_ref().and_then(|data| data.get("recovery"))
        != Some(&serde_json::json!("save_or_refresh"))
    {
        return Err(
            "instance recovery id on the wire stays the honored route, not a catalog rewrite"
                .to_string(),
        );
    }

    let overflow = delivery_omission_diagnostic(&DocumentDeliveryOmission {
        scope: "document",
        selected_count: 1,
        omitted_count: 2,
        total_count: 3,
        count_budget: 1,
        byte_budget: 1024,
        snapshot_profile_budget_identity: "s:p:b".to_string(),
        complete_evidence_identity: "complete".to_string(),
        retrieval_route: "ripr.retrieveOverflow".to_string(),
    });
    let Some(NumberOrString::String(overflow_code)) = overflow.code.as_ref() else {
        return Err(format!(
            "overflow diagnostic must emit a string code, got {:?}",
            overflow.code
        ));
    };
    if overflow_code != DIAGNOSTIC_BUDGET_OMITTED_CODE {
        return Err(format!("overflow code drifted: {overflow_code}"));
    }
    let overflow_meta = metadata_for(overflow_code)
        .ok_or_else(|| "overflow code must resolve to catalog metadata".to_string())?;
    if !overflow_meta
        .recovery_kinds
        .contains(&CatalogRecoveryKind::RetrieveOverflow)
    {
        return Err("overflow catalog metadata drifted".to_string());
    }

    let unsupported = language_not_analyzed_diagnostic(
        LanguageId::Python,
        "src/lib.py",
        &LspAnalysisConfig::default(),
        None,
    );
    let Some(NumberOrString::String(unsupported_code)) = unsupported.code.as_ref() else {
        return Err(format!(
            "unsupported diagnostic must emit a string code, got {:?}",
            unsupported.code
        ));
    };
    if unsupported_code != DIAGNOSTIC_LANGUAGE_NOT_ANALYZED_CODE {
        return Err(format!("unsupported code drifted: {unsupported_code}"));
    }
    let unsupported_entry =
        resolve(unsupported_code).ok_or_else(|| "unsupported code is catalogued".to_string())?;
    if !unsupported_entry.recovery_kinds.is_empty()
        || allow_recovery(unsupported_entry, CatalogRecoveryKind::RefreshAnalysis).is_some()
    {
        return Err("unsupported recovery must stay typed unavailable".to_string());
    }
    Ok(())
}

#[test]
fn gap_record_diagnostic_names_preview_inspection_route() -> Result<(), String> {
    let mut record = gap_record(true);
    record.repairability = "inspect_only".to_string();
    record.language_status = "preview".to_string();
    record.repair_route = None;

    let (_, diagnostic) =
        diagnostic_for_gap_record(Path::new("/repo"), Path::new("ledger.json"), &record)
            .ok_or_else(|| "expected gap diagnostic".to_string())?;

    if diagnostic.severity != Some(DiagnosticSeverity::INFORMATION) {
        return Err(format!(
            "expected information severity, got {:?}",
            diagnostic.severity
        ));
    }
    if !diagnostic.message.contains("Hover for details.")
        || diagnostic.message.contains("code action")
        || diagnostic.message.contains("InspectGap")
        || !diagnostic.message.contains("(Preview language: advisory.)")
    {
        return Err(format!(
            "unexpected preview gap diagnostic message: {}",
            diagnostic.message
        ));
    }
    if diagnostic.related_information.is_some() {
        return Err(format!(
            "a gap without a repair route must not invent relatedInformation: {:?}",
            diagnostic.related_information
        ));
    }
    let hover = crate::lsp::hover::diagnostic_hover_response(&diagnostic);
    let tower_lsp_server::ls_types::HoverContents::Markup(content) = hover.contents else {
        return Err("expected rendered gap hover".to_string());
    };
    assert!(content.value.contains(&record.canonical_gap_id));
    assert!(content.value.contains("inspect_only"));
    assert_eq!(hover.range, Some(diagnostic.range));
    let params = tower_lsp_server::ls_types::CodeActionParams {
        text_document: tower_lsp_server::ls_types::TextDocumentIdentifier {
            uri: "file:///repo/src/pricing.rs"
                .parse::<Uri>()
                .map_err(|error| error.to_string())?,
        },
        range: diagnostic.range,
        context: tower_lsp_server::ls_types::CodeActionContext {
            diagnostics: vec![diagnostic],
            only: None,
            trigger_kind: None,
        },
        work_done_progress_params: Default::default(),
        partial_result_params: Default::default(),
    };
    for enhanced in [false, true] {
        let mut initialize = tower_lsp_server::ls_types::InitializeParams::default();
        if enhanced {
            initialize.capabilities.experimental = Some(serde_json::json!({
                "riprEditor": {"version": "0.11.0", "commands": ["ripr.copyContext"]}
            }));
        }
        let profile =
            crate::lsp::client_features::ClientFeatureProfile::from_initialize_params(&initialize);
        assert_eq!(
            profile.supports_client_command("ripr.copyContext"),
            enhanced
        );
        let actions = crate::lsp::actions::code_action_response(&params, None, &profile);
        assert_eq!(
            actions.len(),
            1,
            "route-less gap has only the refresh action"
        );
    }
    Ok(())
}

#[test]
fn append_gap_record_diagnostics_reads_default_ledger() -> Result<(), String> {
    let root = temp_gap_root()?;
    let ledger_path = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);
    let contents = gap_ledger_json(&root, vec![gap_record(true)]).to_string();
    fs::write(&ledger_path, contents)
        .map_err(|err| format!("write {} failed: {err}", ledger_path.display()))?;

    let mut grouped = std::collections::BTreeMap::new();
    append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);

    let diagnostic_count: usize = grouped.values().map(Vec::len).sum();
    if diagnostic_count != 1 {
        return Err(format!(
            "expected one gap diagnostic, got {diagnostic_count}"
        ));
    }
    let uri = grouped
        .keys()
        .next()
        .ok_or_else(|| "missing diagnostic URI".to_string())?
        .as_str()
        .to_string();
    if !uri.ends_with("/src/pricing.rs") {
        return Err(format!("unexpected diagnostic URI: {uri}"));
    }

    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

#[test]
fn append_gap_record_diagnostics_fails_closed_for_invalid_artifacts() -> Result<(), String> {
    let root = temp_gap_root()?;
    let ledger_path = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);

    let mut stale = gap_ledger_json(&root, vec![gap_record(true)]);
    stale["status"] = serde_json::json!("stale");
    fs::write(&ledger_path, stale.to_string())
        .map_err(|err| format!("write stale ledger failed: {err}"))?;
    let mut grouped = std::collections::BTreeMap::new();
    append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);
    assert!(
        grouped.is_empty(),
        "stale gap artifact must not publish diagnostics"
    );

    fs::write(&ledger_path, "{").map_err(|err| format!("write malformed ledger failed: {err}"))?;
    append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);
    assert!(
        grouped.is_empty(),
        "malformed gap artifact must not publish diagnostics"
    );

    let first_action = serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "first_useful_action",
        "root": ".",
        "status": "actionable",
        "selected": {
            "seam_id": "seam:pricing",
            "path": "src/pricing.rs"
        },
        "target": {
            "file": "tests/pricing.rs",
            "related_test": "tests/pricing.rs::handles_threshold"
        },
        "commands": {
            "verify": "ripr agent verify --root . --json",
            "receipt": "ripr agent receipt --root . --json"
        }
    });
    fs::write(&ledger_path, first_action.to_string())
        .map_err(|err| format!("write wrong-kind ledger failed: {err}"))?;
    append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);
    assert!(
        grouped.is_empty(),
        "non-ledger gap artifact must not publish diagnostics"
    );

    let mut wrong_root = gap_ledger_json(&root, vec![gap_record(true)]);
    wrong_root["root"] = serde_json::json!("/other/workspace");
    fs::write(&ledger_path, wrong_root.to_string())
        .map_err(|err| format!("write wrong-root ledger failed: {err}"))?;
    append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);
    assert!(
        grouped.is_empty(),
        "wrong-root gap artifact must not publish diagnostics"
    );

    let mut disabled_record = gap_record(true);
    disabled_record.language = "python".to_string();
    disabled_record.language_status = "preview".to_string();
    let disabled = gap_ledger_json(&root, vec![disabled_record]);
    fs::write(&ledger_path, disabled.to_string())
        .map_err(|err| format!("write disabled-language ledger failed: {err}"))?;
    append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);
    assert!(
        grouped.is_empty(),
        "disabled preview-language gap artifact must not publish diagnostics"
    );

    fs::write(&ledger_path, "{not json")
        .map_err(|err| format!("write malformed ledger failed: {err}"))?;
    append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);
    assert!(
        grouped.is_empty(),
        "malformed gap artifact must not publish diagnostics"
    );

    let first_useful_action = serde_json::json!({
        "schema_version": "0.1",
        "kind": "first_useful_action",
        "root": ".",
        "canonical_gap_id": "gap:rust:first-useful-action",
        "language": "rust",
        "language_status": "stable",
    });
    fs::write(&ledger_path, first_useful_action.to_string())
        .map_err(|err| format!("write non-ledger artifact failed: {err}"))?;
    append_gap_record_diagnostics(&root, &[LanguageId::Rust], &mut grouped);
    assert!(
        grouped.is_empty(),
        "non-ledger gap artifact must not publish ledger diagnostics"
    );

    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

/// #4287: the LSP loader binds typed recovery to its workspace root, not
/// the server's process working directory. The workspace is a temp
/// directory, so the process working directory (the crate root under
/// test) differs from it; a regeneration display bound to the workspace
/// keeps its typed route, while the process-directory and legacy-only
/// parse paths gain none.
#[test]
fn load_gap_ledger_records_binds_typed_routes_to_the_workspace_root() -> Result<(), String> {
    let root = temp_gap_root()?;
    let result = (|| {
        let cwd = std::env::current_dir().map_err(|err| err.to_string())?;
        if crate::agent::loop_commands::bound_root_path(&root)
            == crate::agent::loop_commands::bound_root_path(&cwd)
        {
            return Err("the workspace must differ from the process working directory".into());
        }
        let workspace = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
        let display = crate::agent::loop_commands::check_repo_exposure_command(
            &workspace,
            "instant",
            "target/ripr/reports/repo-exposure.json",
        );
        let mut record = gap_record(true);
        record.regeneration_commands = vec![display.clone()];
        let contents = gap_ledger_json(&root, vec![record]).to_string();
        fs::write(root.join(DEFAULT_GAP_DECISION_LEDGER_OUT), &contents)
            .map_err(|err| format!("write ledger failed: {err}"))?;

        let (records, _) = load_gap_ledger_records(
            &root,
            &[LanguageId::Rust],
            &crate::config::RiprConfig::default(),
        );
        let Some((_, records)) = records else {
            return Err("a usable ledger must return its records".to_string());
        };
        let typed = records[0]
            .command_specs
            .as_ref()
            .map(|specs| specs.regeneration.clone())
            .unwrap_or_default();
        if typed.len() != 1
            || !typed[0].args.windows(2).any(|pair| pair == ["--root", "."])
            || typed[0].expected_writes
                != vec!["target/ripr/reports/repo-exposure.json".to_string()]
        {
            return Err(format!(
                "a workspace-bound display must keep its typed route: {display} -> {typed:?}"
            ));
        }

        // The same ledger parsed against the process working directory,
        // and on the legacy-only path, stays legacy-string-only.
        let untyped = |records: Vec<GapRecord>| {
            records[0].regeneration_commands == vec![display.clone()]
                && records[0]
                    .command_specs
                    .as_ref()
                    .is_none_or(|specs| specs.regeneration.is_empty())
        };
        if !untyped(crate::output::gap_decision_ledger::parse_gap_records_json(
            &contents,
        )?) {
            return Err("the process-directory parse must not bind a foreign root".into());
        }
        if !untyped(
            crate::output::gap_decision_ledger::parse_gap_records_json_for_root(&contents, None)?,
        ) {
            return Err("the legacy-only parse must not recover typed routes".into());
        }
        Ok(())
    })();
    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    result
}

#[test]
fn load_gap_ledger_records_types_every_failure_mode() -> Result<(), String> {
    // RIPR-SPEC-0141 (#1997): the ledger is read, validated, and parsed
    // once per refresh; every failure mode becomes a typed bounded
    // component outcome instead of hidden stderr, and a usable ledger
    // returns its records with a complete outcome.
    let root = temp_gap_root()?;
    let ledger_path = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);

    // Absent ledger: a normal state that records no outcome.
    let (records, outcome) = load_gap_ledger_records(
        &root,
        &[LanguageId::Rust],
        &crate::config::RiprConfig::default(),
    );
    if records.is_some() || outcome.is_some() {
        return Err("an absent ledger must record no outcome".to_string());
    }

    // Usable ledger: parsed records plus a complete outcome.
    fs::write(
        &ledger_path,
        gap_ledger_json(&root, vec![gap_record(true)]).to_string(),
    )
    .map_err(|err| format!("write ledger failed: {err}"))?;
    let (records, outcome) = load_gap_ledger_records(
        &root,
        &[LanguageId::Rust],
        &crate::config::RiprConfig::default(),
    );
    let Some((_, records)) = records else {
        return Err("a usable ledger must return its records".to_string());
    };
    if records.len() != 1 {
        return Err(format!("expected one gap record, got {}", records.len()));
    }
    let outcome = outcome.ok_or_else(|| "a usable ledger must record an outcome".to_string())?;
    if outcome.component != AnalysisComponent::GapLedger || outcome.state.as_str() != "complete" {
        return Err(format!(
            "expected a complete gap_ledger outcome: {outcome:?}"
        ));
    }

    // The same ledger under Git: no run in this checkout has to have written it.
    crate::testing::fixture_git::fixture_git_ok(&root, &["init"])?;
    crate::testing::fixture_git::fixture_git_ok(&root, &["add", "--force", "."])?;
    let tracked = ledger_outcome(&root)?;
    if tracked.kind != Some("tracked_by_git") || tracked.recovery != Some(TRACKED_REPORT_RECOVERY) {
        return Err(format!("expected a tracked_by_git outcome: {tracked:?}"));
    }
    crate::testing::fixture_git::fixture_git_ok(&root, &["rm", "-r", "--cached", "--quiet", "."])?;

    // Malformed JSON: failed outcome with the parse kind, a bounded
    // message, and the recovery route — no records.
    fs::write(&ledger_path, "{not json")
        .map_err(|err| format!("write malformed ledger failed: {err}"))?;
    let (records, outcome) = load_gap_ledger_records(
        &root,
        &[LanguageId::Rust],
        &crate::config::RiprConfig::default(),
    );
    let outcome = outcome.ok_or_else(|| "a malformed ledger must record an outcome".to_string())?;
    if records.is_some()
        || outcome.state.as_str() != "failed"
        || outcome.kind != Some("gap_ledger_parse_failed")
        || outcome.message.is_none()
        || outcome.recovery.is_none()
        || !outcome.is_degraded()
    {
        return Err(format!("unexpected malformed-ledger outcome: {outcome:?}"));
    }

    // Wrong artifact kind at the ledger path.
    let first_action = serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "first_useful_action",
        "root": ".",
        "status": "actionable",
        "selected": {
            "seam_id": "seam:pricing",
            "path": "src/pricing.rs"
        },
        "target": {
            "file": "tests/pricing.rs",
            "related_test": "tests/pricing.rs::handles_threshold"
        },
        "commands": {
            "verify": "ripr agent verify --root . --json",
            "receipt": "ripr agent receipt --root . --json"
        }
    });
    fs::write(&ledger_path, first_action.to_string())
        .map_err(|err| format!("write wrong-kind ledger failed: {err}"))?;
    let (records, outcome) = load_gap_ledger_records(
        &root,
        &[LanguageId::Rust],
        &crate::config::RiprConfig::default(),
    );
    let outcome =
        outcome.ok_or_else(|| "a wrong-kind ledger must record an outcome".to_string())?;
    if records.is_some()
        || outcome.state.as_str() != "failed"
        || outcome.kind != Some("gap_ledger_wrong_kind")
    {
        return Err(format!("unexpected wrong-kind ledger outcome: {outcome:?}"));
    }

    // A stale ledger surfaces the validation rejection code as the kind.
    let mut stale = gap_ledger_json(&root, vec![gap_record(true)]);
    stale["status"] = serde_json::json!("stale");
    fs::write(&ledger_path, stale.to_string())
        .map_err(|err| format!("write stale ledger failed: {err}"))?;
    let (records, outcome) = load_gap_ledger_records(
        &root,
        &[LanguageId::Rust],
        &crate::config::RiprConfig::default(),
    );
    let outcome = outcome.ok_or_else(|| "a stale ledger must record an outcome".to_string())?;
    if records.is_some()
        || outcome.state.as_str() != "failed"
        || outcome.kind != Some("stale_artifact")
    {
        return Err(format!("unexpected stale-ledger outcome: {outcome:?}"));
    }

    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    Ok(())
}

#[test]
fn diagnostic_message_is_plain_words_for_every_class() -> Result<(), String> {
    // #10695: every class reads as plain words, with conservative static
    // wording (an absent detected path is not "no test checks this").
    let expected = [
        (
            SeamGripClass::Opaque,
            "ripr cannot fully determine how tests exercise this",
        ),
        (SeamGripClass::Ungripped, "No test path detected for this"),
        (
            SeamGripClass::WeaklyGripped,
            "Tests only loosely check this",
        ),
        (
            SeamGripClass::ReachableUnrevealed,
            "Tests appear to reach this code, but nothing found would notice a change",
        ),
        (
            SeamGripClass::ActivationUnknown,
            "ripr cannot tell whether a test runs this with a changed value",
        ),
        (
            SeamGripClass::PropagationUnknown,
            "ripr cannot tell whether a change here reaches anything a test checks",
        ),
        (
            SeamGripClass::ObservationUnknown,
            "ripr cannot tell whether a test observes the changed result",
        ),
        (
            SeamGripClass::DiscriminationUnknown,
            "ripr cannot tell whether the test's check notices the change",
        ),
    ];
    for (class, phrase) in expected {
        let message = lsp_seam_message(&classified(class));
        if message != format!("{phrase}: amount >= discount_threshold") {
            return Err(format!("unexpected message for {class:?}: {message}"));
        }
        let lowered = message.to_lowercase();
        if lowered.contains("predicate_boundary")
            || lowered.contains("grip")
            || lowered.contains("seam")
        {
            return Err(format!("jargon in seam message: {message}"));
        }
    }
    let entry = classified(SeamGripClass::WeaklyGripped);
    let diag = diagnostic_for_classified_seam(Path::new("/repo"), &entry)
        .ok_or_else(|| "expected diagnostic".to_string())?;
    let data = diag.data.as_ref().ok_or("missing diagnostic data")?;
    if data["seam_kind"] != "predicate_boundary" {
        return Err(format!("seam kind left the data payload: {data}"));
    }
    Ok(())
}

fn gap_record(lsp_eligible: bool) -> GapRecord {
    let mut projection_eligibility = BTreeMap::new();
    projection_eligibility.insert(
        "lsp_diagnostic".to_string(),
        ProjectionEligibility {
            eligible: lsp_eligible,
            reason: "local_file_scope".to_string(),
        },
    );
    GapRecord {
    source_currentness: Some("candidate_current".to_string()),
        gap_id: "gap:pr:pricing:threshold-boundary".to_string(),
        canonical_gap_id: "gap:rust:pricing:threshold-boundary".to_string(),
        seam_id: None,
        kind: "MissingBoundaryAssertion".to_string(),
        language: "rust".to_string(),
        language_status: "stable".to_string(),
        scope: "pr_local".to_string(),
        evidence_class: "presentation_text".to_string(),
        gap_state: "actionable".to_string(),
        policy_state: "new".to_string(),
        repairability: "repairable".to_string(),
        repair_route: Some(GapRepairRoute {
            route_kind: "AddBoundaryAssertion".to_string(),
            target_file: Some("tests/pricing.rs".to_string()),
            target_line: Some(33),
            related_test: Some("tests/pricing.rs::discount_threshold".to_string()),
            assertion_shape: Some("assert_eq!(price(threshold), expected)".to_string()),
            missing_discriminator: Some("amount == threshold".to_string()),
            changed_behavior: Some("amount >= threshold".to_string()),
            inspection_command: None,
            proposed_target: None,
            stop_conditions: vec!["Stop if the target owner moved.".to_string()],
        }),
        static_limit_kind: None,
        static_limit_detail: None,
        static_limits: Vec::new(),
        anchor: Some(GapAnchor {
            file: Some("src/pricing.rs".to_string()),
            line: Some(42),
            owner: Some("pricing::discounted_total".to_string()),
            dedupe_fingerprint: Some("gap:rust:pricing:threshold-boundary".to_string()),
            changed_expression: None,
        }),
        evidence_ids: vec!["evidence:pricing".to_string()],
        projection_eligibility,
        verification_commands: vec!["cargo xtask fixtures boundary_gap".to_string()],
        command_specs: None,
        receipt_command: Some(
            "ripr outcome --before target/ripr/workflow/before.json --after target/ripr/workflow/after.json --out target/ripr/receipts/pricing.json".to_string(),
        ),
        regeneration_commands: Vec::new(),
        receipt: None,
        safe_gate_predicate: None,
        authority_boundary: "advisory".to_string(),
        typescript_package_root: None,
        verify_cwd: None,
        project_verify: None,
        finding_summary: None,
    }
}

/// A ledger stamped as the producer stamps it (#4544). The fixture files
/// are absent under every test root, so the stamp records `null` digests
/// and stays current until a test creates one of them.
fn gap_ledger_json(root: &Path, records: Vec<GapRecord>) -> serde_json::Value {
    crate::output::gap_source_subject::with_source_subject_for_test(
        root,
        unstamped_gap_ledger_json(records),
    )
}

fn unstamped_gap_ledger_json(records: Vec<GapRecord>) -> serde_json::Value {
    serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "gap_decision_ledger",
        "status": "advisory",
        "root": ".",
        "records": records,
    })
}

fn write_file(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("create {} failed: {err}", parent.display()))?;
    }
    fs::write(path, contents).map_err(|err| format!("write {} failed: {err}", path.display()))
}

fn published_gap_diagnostics(root: &Path) -> usize {
    let mut grouped = std::collections::BTreeMap::new();
    append_gap_record_diagnostics(root, &[LanguageId::Rust], &mut grouped);
    grouped.values().map(Vec::len).sum()
}

fn ledger_outcome(root: &Path) -> Result<ComponentOutcome, String> {
    load_gap_ledger_records(
        root,
        &[LanguageId::Rust],
        &crate::config::RiprConfig::default(),
    )
    .1
    .ok_or_else(|| "a present ledger must record an outcome".to_string())
}

/// #4544: the ledger's `source_subject` stamp gates projection. Unchanged
/// files publish the gap; an edited anchor file, a deleted related test,
/// or a ledger without a stamp publishes nothing and discloses a typed
/// outcome that names the regeneration command.
#[test]
fn gap_ledger_source_subject_gates_diagnostic_projection() -> Result<(), String> {
    let root = temp_gap_root()?;
    let result = (|| {
        let anchor = root.join("src/pricing.rs");
        let related_test = root.join("tests/pricing.rs");
        write_file(&anchor, "pub fn discount(amount: u64) -> u64 { amount }\n")?;
        write_file(&related_test, "#[test]\nfn discount_threshold() {}\n")?;
        let ledger_path = root.join(DEFAULT_GAP_DECISION_LEDGER_OUT);
        let stamped = crate::output::gap_source_subject::with_source_subject_for_test(
            &root,
            unstamped_gap_ledger_json(vec![gap_record(true)]),
        );
        let stamped_paths = stamped["source_subject"]["files"]
            .as_array()
            .map(|files| {
                files
                    .iter()
                    .map(|file| file["path"].as_str().unwrap_or_default().to_string())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if stamped_paths != ["src/pricing.rs", "tests/pricing.rs"] {
            return Err(format!("unexpected stamped paths: {stamped_paths:?}"));
        }
        write_file(&ledger_path, &stamped.to_string())?;

        // Unchanged files: the gap is still published.
        if published_gap_diagnostics(&root) != 1 {
            return Err("an unchanged workspace must publish the gap".to_string());
        }
        if ledger_outcome(&root)?.state.as_str() != "complete" {
            return Err("an unchanged workspace must keep a complete outcome".to_string());
        }
        let report = validate_workspace_gap_artifact_report(
            &root,
            &[LanguageId::Rust],
            &crate::config::RiprConfig::default(),
        );
        if !report.rejections.is_empty() {
            return Err(format!("unexpected rejections: {:?}", report.rejections));
        }

        // Anchor file edited (a branch switch or edit): withheld as stale.
        write_file(
            &anchor,
            "pub fn discount(amount: u64) -> u64 { amount + 1 }\n",
        )?;
        if published_gap_diagnostics(&root) != 0 {
            return Err("an edited anchor file must withhold the gap".to_string());
        }
        let outcome = ledger_outcome(&root)?;
        if outcome.kind != Some("stale_subject")
            || !outcome.is_degraded()
            || outcome.recovery != Some(SOURCE_SUBJECT_LEDGER_RECOVERY)
            || !SOURCE_SUBJECT_LEDGER_RECOVERY.contains("ripr reports gap-ledger")
        {
            return Err(format!("unexpected stale-subject outcome: {outcome:?}"));
        }
        let report = validate_workspace_gap_artifact_report(
            &root,
            &[LanguageId::Rust],
            &crate::config::RiprConfig::default(),
        );
        if report.rejections
            != vec![GapArtifactRejection::StaleSubject(
                "src/pricing.rs".to_string(),
            )]
        {
            return Err(format!("unexpected rejections: {:?}", report.rejections));
        }
        if derive_run_status(&[], &report.rejections, &[], false, false, &[]) != "stale" {
            return Err("a stale subject must make the run stale".to_string());
        }
        let cache = cache_component_outcome(&report.rejections);
        if cache.kind != Some("stale_subject") || cache.recovery != Some(SOURCE_SUBJECT_RECOVERY) {
            return Err(format!("unexpected cache outcome: {cache:?}"));
        }

        // Restoring the stamped bytes makes the ledger current again, so
        // the check is content identity, not a timestamp.
        write_file(&anchor, "pub fn discount(amount: u64) -> u64 { amount }\n")?;
        if published_gap_diagnostics(&root) != 1 {
            return Err("restored stamped content must publish the gap again".to_string());
        }

        // Related test file deleted: withheld as stale.
        fs::remove_file(&related_test)
            .map_err(|err| format!("remove related test failed: {err}"))?;
        if published_gap_diagnostics(&root) != 0 {
            return Err("a deleted related test must withhold the gap".to_string());
        }
        let report = validate_workspace_gap_artifact_report(
            &root,
            &[LanguageId::Rust],
            &crate::config::RiprConfig::default(),
        );
        if report.rejections
            != vec![GapArtifactRejection::StaleSubject(
                "tests/pricing.rs".to_string(),
            )]
        {
            return Err(format!("unexpected rejections: {:?}", report.rejections));
        }

        // A ledger from an older build carries no stamp: unverifiable.
        write_file(&related_test, "#[test]\nfn discount_threshold() {}\n")?;
        write_file(
            &ledger_path,
            &unstamped_gap_ledger_json(vec![gap_record(true)]).to_string(),
        )?;
        if published_gap_diagnostics(&root) != 0 {
            return Err("an unstamped ledger must not be projected as current".to_string());
        }
        let outcome = ledger_outcome(&root)?;
        if outcome.kind != Some("unverifiable_subject") || !outcome.is_degraded() {
            return Err(format!("unexpected unstamped outcome: {outcome:?}"));
        }
        let report = validate_workspace_gap_artifact_report(
            &root,
            &[LanguageId::Rust],
            &crate::config::RiprConfig::default(),
        );
        if report.rejections
            != vec![GapArtifactRejection::UnverifiableSubject(
                "source_subject_missing",
            )]
        {
            return Err(format!("unexpected rejections: {:?}", report.rejections));
        }
        if derive_run_status(&[], &report.rejections, &[], false, false, &[]) != "cache_limited" {
            return Err("an unverifiable subject must limit the run".to_string());
        }
        if cache_component_outcome(&report.rejections).kind != Some("unverifiable_subject") {
            return Err("the cache outcome must name the unverifiable subject".to_string());
        }
        Ok(())
    })();
    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    result
}

/// #4001 controls 1, 8 and 11: a gap record's portable `--root .`
/// commands are projected with the selected workspace root, never the
/// server's working directory, and relocated checkouts keep one
/// normalized diagnostic identity.
#[test]
fn gap_diagnostic_commands_bind_the_selected_root_not_the_server_cwd() -> Result<(), String> {
    let root_a = temp_gap_root()?;
    // A path that needs quoting where `root_a` does not: the projection
    // must still give both the same identity.
    let root_b = temp_gap_root_named("relocated checkout")?;
    let result = (|| {
        let mut record = gap_record(true);
        record.verification_commands = vec!["ripr agent verify --root . --json".to_string()];
        record.receipt_command =
            Some("ripr agent receipt --root . --json > target/ripr/receipts/gap.json".to_string());
        let ledger = Path::new("target/ripr/reports/gap-decision-ledger.json");
        let render = |root: &Path| {
            let bound = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
            let data = gap_record_diagnostic_data_with_causal(root, ledger, &record, None);
            (bound, data)
        };
        let (bound_a, data_a) = render(&root_a);
        // Discriminator: the selected root is not the process CWD, so a
        // projection that fell back to `.` or the CWD cannot pass.
        let cwd = crate::agent::loop_commands::bound_root(".");
        if bound_a == cwd {
            return Err(format!("fixture root must differ from the CWD: {bound_a}"));
        }
        let arg_a = crate::agent::loop_commands::shell_arg(&bound_a);
        let expected_verify = format!("ripr agent verify --root {arg_a} --json");
        let expected_receipt = format!(
            "ripr agent receipt --root {arg_a} --json > {}",
            crate::agent::loop_commands::shell_arg(
                &crate::agent::loop_commands::anchored_redirect_target(
                    &bound_a,
                    "target/ripr/receipts/gap.json",
                )
            )
        );
        if data_a["verification_commands"] != serde_json::json!([expected_verify])
            || data_a["receipt_command"] != serde_json::json!(expected_receipt)
        {
            return Err(format!("commands did not bind the selected root: {data_a}"));
        }
        // The gap's own hover shows the verify command its data carries.
        let hover = gap_data_hover(data_a.clone())?;
        if !hover.contains(&format!("- verify: `{expected_verify}`")) {
            return Err(format!("the hover must show {expected_verify:?}:\n{hover}"));
        }

        // Relocated checkout: a different display, the same identity.
        let (_, data_b) = render(&root_b);
        if data_a["receipt_command"] == data_b["receipt_command"] {
            return Err("relocated checkouts must render distinct roots".to_string());
        }
        let diagnostic = |data: serde_json::Value| Diagnostic {
            range: Range::default(),
            message: "gap".to_string(),
            data: Some(data),
            ..Diagnostic::default()
        };
        let digest_a = normalized_diagnostic_payload_digest(&root_a, &[diagnostic(data_a)]);
        let digest_b = normalized_diagnostic_payload_digest(&root_b, &[diagnostic(data_b)]);
        if digest_a != digest_b {
            return Err("relocated checkouts must share one diagnostic identity".to_string());
        }
        Ok(())
    })();
    fs::remove_dir_all(&root_a)
        .map_err(|err| format!("remove temp root {} failed: {err}", root_a.display()))?;
    fs::remove_dir_all(&root_b)
        .map_err(|err| format!("remove temp root {} failed: {err}", root_b.display()))?;
    result
}

const PORTABLE_REGENERATION: &str = "ripr check --root . --mode instant --format repo-exposure-json > target/ripr/reports/repo-exposure.json";

/// A record whose legacy regeneration strings are `commands`, with one typed
/// spec whose route is the canonical repo-exposure check and whose display is
/// `spec_display`.
fn regeneration_record(commands: &[&str], spec_display: &str) -> Result<GapRecord, String> {
    let mut spec = crate::agent::command_specs::report_regeneration_command_spec_from_display(
        PORTABLE_REGENERATION,
        Path::new("."),
    )
    .ok_or("the repo-exposure check route was not recoverable")?;
    spec.display = spec_display.to_string();
    let mut record = gap_record(true);
    record.regeneration_commands = commands.iter().map(|text| text.to_string()).collect();
    record
        .command_specs
        .get_or_insert_with(Default::default)
        .regeneration = vec![spec];
    Ok(record)
}

fn regeneration_data(root: &Path, record: &GapRecord) -> serde_json::Value {
    gap_record_diagnostic_data_with_causal(
        root,
        Path::new("target/ripr/reports/gap-decision-ledger.json"),
        record,
        None,
    )
}

fn gap_data_diagnostic(data: serde_json::Value) -> Diagnostic {
    Diagnostic {
        range: Range::default(),
        message: "gap".to_string(),
        code: Some(NumberOrString::String("ripr-gap-Test".to_string())),
        source: Some("ripr".to_string()),
        data: Some(data),
        ..Diagnostic::default()
    }
}

fn gap_data_hover(data: serde_json::Value) -> Result<String, String> {
    let hover = crate::lsp::hover::diagnostic_hover_response(&gap_data_diagnostic(data));
    match hover.contents {
        tower_lsp_server::ls_types::HoverContents::Markup(markup) => Ok(markup.value),
        other => Err(format!("expected markup hover, got {other:?}")),
    }
}

/// #4001 controls 8 and 11: the regeneration strings and the typed spec's
/// display name the selected root in the diagnostic data and the hover, while
/// the typed route and the normalized identity stay portable.
#[test]
fn regeneration_displays_bind_the_selected_root_and_keep_a_portable_route() -> Result<(), String> {
    let record = regeneration_record(&[PORTABLE_REGENERATION], PORTABLE_REGENERATION)?;
    let recorded = record
        .command_specs
        .as_ref()
        .and_then(|specs| specs.regeneration.first())
        .ok_or("fixture record lost its typed spec")?;
    let mut digests = Vec::new();
    // The second root needs quoting where the first does not.
    for root in ["/workspace", "/relocated & checkout"] {
        // Windows needs a drive before it calls the path absolute.
        let root = &std::path::absolute(root).map_err(|err| format!("{root}: {err}"))?;
        let data = regeneration_data(root, &record);
        let expected = crate::agent::loop_commands::check_repo_exposure_command(
            &crate::agent::loop_commands::bound_root(&root.to_string_lossy()),
            "instant",
            "target/ripr/reports/repo-exposure.json",
        );
        assert_eq!(data["regeneration_commands"], serde_json::json!([expected]));
        let projected: CommandSpec =
            serde_json::from_value(data["regeneration_command_specs"][0].clone())
                .map_err(|err| format!("projected spec does not parse: {err}"))?;
        assert_eq!(projected.display, expected);
        assert!(projected.same_route(recorded), "{projected:?}");
        assert!(data.get("regeneration_commands_withheld").is_none());

        let hover = gap_data_hover(data.clone())?;
        for line in [
            format!("- regenerate (shell_required): `{expected}`"),
            format!("- regenerate: `{expected}`"),
        ] {
            if !hover.contains(&line) {
                return Err(format!("missing {line:?} in:\n{hover}"));
            }
        }
        if hover.contains("--root . ") || hover.contains("not shown") {
            return Err(format!("hover kept a portable root:\n{hover}"));
        }
        digests.push(normalized_diagnostic_payload_digest(
            root,
            &[gap_data_diagnostic(data)],
        ));
    }
    assert_eq!(
        digests[0], digests[1],
        "relocated checkouts must share one diagnostic identity"
    );
    Ok(())
}

/// #4001: an unsafe or foreign-root regeneration command is withheld from the
/// data and the hover says so; a sibling command that binds is still shown.
#[test]
fn unbindable_regeneration_commands_are_withheld_with_a_reason() -> Result<(), String> {
    let root = Path::new("/workspace");
    let withheld =
        "- regenerate: not shown: the recorded command cannot be bound to this workspace root";
    for (refused, leak) in [
        ("ripr check --root . --json; echo injected", "injected"),
        ("ripr check --root /elsewhere --json", "elsewhere"),
        ("ripr check --root elsewhere --json", "elsewhere"),
    ] {
        let sibling = "cargo xtask ripr-pr --check";
        let data = regeneration_data(root, &regeneration_record(&[refused, sibling], refused)?);
        assert_eq!(data["regeneration_commands"], serde_json::json!([sibling]));
        assert_eq!(data["regeneration_command_specs"], serde_json::json!([]));
        assert_eq!(data["regeneration_commands_withheld"], true);
        let hover = gap_data_hover(data)?;
        if !hover.contains(withheld) || !hover.contains(&format!("- regenerate: `{sibling}`")) {
            return Err(format!(
                "{refused:?} was not withheld with a reason:\n{hover}"
            ));
        }
        if hover.contains(leak) {
            return Err(format!("hover prints a withheld command:\n{hover}"));
        }

        // Only the typed display is refused: the string still shows, and the
        // withheld spec is still disclosed.
        let data = regeneration_data(root, &regeneration_record(&[sibling], refused)?);
        assert_eq!(data["regeneration_command_specs"], serde_json::json!([]));
        assert!(gap_data_hover(data)?.contains(withheld));
    }
    Ok(())
}

/// A bound display past the `CommandSpec` limit is no longer a valid spec, so
/// it is withheld rather than projected as one.
#[test]
fn regeneration_spec_that_outgrows_its_display_limit_is_withheld() -> Result<(), String> {
    let record = regeneration_record(&[], PORTABLE_REGENERATION)?;
    let long_root = PathBuf::from(format!("/{}", "deep/".repeat(110)));
    let data = regeneration_data(&long_root, &record);
    assert_eq!(data["regeneration_command_specs"], serde_json::json!([]));
    assert_eq!(data["regeneration_commands_withheld"], true);
    Ok(())
}

#[test]
fn gap_diagnostic_projects_only_producer_owned_discriminator() -> Result<(), String> {
    let root = temp_gap_root()?;
    let result = (|| {
        let record = gap_record(true);
        let data = gap_record_diagnostic_data_with_causal(
            &root,
            Path::new("target/ripr/reports/gap-decision-ledger.json"),
            &record,
            None,
        );
        if data["missing_discriminator"] != "amount == threshold" {
            return Err(format!(
                "producer discriminator was not projected at the diagnostic root: {data}"
            ));
        }

        let mut without = record;
        if let Some(route) = without.repair_route.as_mut() {
            route.missing_discriminator = None;
            route.assertion_shape = Some("assert_eq!(price(threshold), expected)".to_string());
            route.changed_behavior = Some("amount >= threshold".to_string());
        }
        let data = gap_record_diagnostic_data_with_causal(
            &root,
            Path::new("target/ripr/reports/gap-decision-ledger.json"),
            &without,
            None,
        );
        if data.get("missing_discriminator").is_some() {
            return Err(format!(
                "prose-only repair route fabricated a discriminator: {data}"
            ));
        }
        Ok(())
    })();
    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    result
}

/// FIX (round-1 review): a persisted legacy ledger (string-only
/// regeneration commands) gains typed regeneration specs at parse time,
/// and the LSP diagnostic payload carries them as
/// `regeneration_command_specs`.
#[test]
fn persisted_legacy_ledger_parse_enriches_diagnostic_payload_specs() -> Result<(), String> {
    let legacy_ledger = serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "gap_decision_ledger",
        "status": "advisory",
        "root": ".",
        "records": [{
            "gap_id": "gap:legacy-regen",
            "canonical_gap_id": "gap:legacy-regen",
            "kind": "MissingValueAssertion",
            "language": "rust",
            "language_status": "stable",
            "scope": "pr_local",
            "evidence_class": "already_observed",
            "gap_state": "actionable",
            "policy_state": "new",
            "repairability": "repairable",
            "authority_boundary": "advisory",
            "regeneration_commands": [
                "ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md"
            ]
        }]
    });
    let records =
        crate::output::gap_decision_ledger::parse_gap_records_json(&legacy_ledger.to_string())?;
    let record = records
        .first()
        .ok_or("legacy ledger parse returned no records")?;
    let specs = record
        .command_specs
        .as_ref()
        .ok_or("parsed legacy record did not gain typed command specs")?;
    if specs.regeneration.len() != 1
        || specs.regeneration[0].command_id != "ripr:reports:gap-ledger"
    {
        return Err(format!(
            "parsed legacy record carried unexpected regeneration specs: {:?}",
            specs.regeneration
        ));
    }

    let root = temp_gap_root()?;
    let data = gap_record_diagnostic_data_with_causal(
        &root,
        Path::new("target/ripr/reports/gap-decision-ledger.json"),
        record,
        None,
    );
    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    let payload_specs = data
        .get("regeneration_command_specs")
        .and_then(serde_json::Value::as_array)
        .ok_or("diagnostic payload omitted regeneration_command_specs")?;
    if payload_specs.len() != 1
        || payload_specs[0]
            .get("command_id")
            .and_then(serde_json::Value::as_str)
            != Some("ripr:reports:gap-ledger")
    {
        return Err(format!(
            "diagnostic payload carried unexpected regeneration specs: {data}"
        ));
    }
    if data.get("regeneration_command_specs_error").is_some() {
        return Err(format!(
            "a successful serialization must not carry an error entry: {data}"
        ));
    }
    Ok(())
}

/// FIX (round-2 review): a serialization failure must surface as the
/// named `regeneration_command_specs_error` entry instead of collapsing
/// into an empty collection that reads as "no typed routes". Real
/// `CommandSpec` values cannot force `serde_json::to_value` to fail
/// (all fields are strings, sequences, and integers), so the failure
/// branch is pinned through the shared payload helper with a poison
/// serializer input.
#[test]
fn regeneration_specs_payload_surfaces_serialization_failures() -> Result<(), String> {
    struct Poison;
    impl serde::Serialize for Poison {
        fn serialize<S: serde::Serializer>(&self, _serializer: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("poisoned spec"))
        }
    }
    let (value, error) = regeneration_specs_payload(&[Poison]);
    if !value.as_array().is_some_and(|entries| entries.is_empty()) {
        return Err(format!(
            "a failed serialization must render no specs: {value}"
        ));
    }
    let error = error.ok_or("a serialization failure was not disclosed")?;
    if !error.contains("poisoned spec") {
        return Err(format!("the error entry lost the failure detail: {error}"));
    }

    let spec = crate::agent::command_specs::report_regeneration_command_spec_from_display(
        "ripr reports gap-ledger --repo-exposure repo.json --out ledger.json --out-md ledger.md",
        std::path::Path::new("."),
    )
    .ok_or("canonical gap-ledger route was not recoverable")?;
    let (value, error) = regeneration_specs_payload(std::slice::from_ref(&spec));
    if error.is_some() {
        return Err("a serializable spec must not produce an error entry".to_string());
    }
    if value[0]
        .get("command_id")
        .and_then(serde_json::Value::as_str)
        != Some("ripr:reports:gap-ledger")
    {
        return Err(format!("the payload lost the spec: {value}"));
    }
    Ok(())
}

fn temp_gap_root() -> Result<PathBuf, String> {
    temp_gap_root_named("ripr-lsp-gap-diagnostics")
}

fn temp_gap_root_named(name: &str) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("system clock before UNIX_EPOCH: {err}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("{name}-{}-{stamp}", std::process::id()));
    fs::create_dir_all(root.join("target/ripr/reports"))
        .map_err(|err| format!("create temp root {} failed: {err}", root.display()))?;
    Ok(root)
}

#[test]
fn absolute_related_test_path_joins_repo_root_for_relative_paths() {
    let test = RelatedTest {
        name: "tests::pricing::handles_discount".to_string(),
        file: PathBuf::from("tests/pricing.rs"),
        line: 33,
        oracle: None,
        oracle_kind: crate::domain::OracleKind::ExactValue,
        oracle_strength: crate::domain::OracleStrength::Weak,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    };

    let path = absolute_related_test_path(Path::new("/repo"), &test);
    assert_eq!(path, Path::new("/repo/tests/pricing.rs"));
}

#[test]
fn absolute_related_test_path_keeps_absolute_paths() {
    let test = RelatedTest {
        name: "tests::pricing::handles_discount".to_string(),
        file: PathBuf::from("/tmp/workspace/tests/pricing.rs"),
        line: 33,
        oracle: None,
        oracle_kind: crate::domain::OracleKind::ExactValue,
        oracle_strength: crate::domain::OracleStrength::Weak,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    };

    let path = absolute_related_test_path(Path::new("/repo"), &test);
    assert_eq!(path, Path::new("/tmp/workspace/tests/pricing.rs"));
}

#[test]
fn partition_drops_anchors_no_module_tree_reaches() -> Result<(), String> {
    // #4435: the editor partition consults the same module-tree
    // evidence as the diff loop, so an orphan anchor is out of scope
    // and a declared module stays published.
    let root = temp_gap_root()?;
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
        ),
        ("src/lib.rs", "pub mod used;\npub mod fixtures;\n"),
        ("src/fixtures/mod.rs", ""),
        ("src/fixtures/copy.rs", ""),
        ("src/used.rs", ""),
        ("src/unused.rs", ""),
    ] {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(&path, text).map_err(|err| err.to_string())?;
    }
    let paths = [
        "src/used.rs",
        "src/unused.rs",
        "src/fixtures/mod.rs",
        "src/fixtures/copy.rs",
    ];
    let findings = paths
        .into_iter()
        .map(|file| {
            let mut finding = crate::lsp::tests::sample_finding();
            finding.probe.location.file = root.join(file);
            finding
        })
        .collect::<Vec<_>>();

    let (scoped, out_of_scope) = partition_out_of_scope_test_file_findings(
        &root,
        &crate::config::RiprConfig::default(),
        findings,
    );

    assert_eq!(out_of_scope, 2);
    assert_eq!(
        scoped
            .iter()
            .map(|finding| finding.probe.location.file.clone())
            .collect::<Vec<_>>(),
        vec![root.join("src/used.rs"), root.join("src/fixtures/mod.rs")]
    );
    fs::remove_dir_all(&root).map_err(|err| err.to_string())
}

#[test]
fn stored_project_pytest_argv_must_match_the_recorded_root_command() -> Result<(), String> {
    use crate::output::python_repair_card::ProjectPytestRoute;
    let mut record = gap_record(true);
    record.language = "python".into();
    record.verification_commands = vec!["python -m pytest py/test_prices.py::test_total".into()];
    let repair = record.repair_route.as_mut().ok_or("no repair")?;
    repair.target_file = Some("py/test_prices.py".into());
    repair.related_test = Some("test_total".into());
    let mut stored = serde_json::to_value(&record).map_err(|error| error.to_string())?;
    let decode = |stored: &serde_json::Value| {
        serde_json::from_value::<GapRecord>(stored.clone()).map_err(|error| error.to_string())
    };
    stored["project_verify"] = serde_json::json!({ "cwd": "py", "program": "python", "args": ["-m","pytest","test_prices.py::test_total"] });
    assert!(ProjectPytestRoute::from_record(&decode(&stored)?).is_some());
    stored["project_verify"]["args"][2] = "test_prices.py::test_elsewhere".into();
    assert!(ProjectPytestRoute::from_record(&decode(&stored)?).is_none());
    stored["project_verify"] = "unstructured legacy value".into();
    let recovered = decode(&stored)?;
    assert!(ProjectPytestRoute::from_record(&recovered).is_none());
    assert_eq!(
        recovered.verification_commands,
        record.verification_commands
    );
    Ok(())
}

/// A Windows ledger preserves its root-relative command. Named project
/// options are rebuilt from the same test, confined to the selected workspace.
#[cfg(windows)]
#[test]
fn windows_project_pytest_diagnostic_confines_the_copy_and_keeps_the_root_command()
-> Result<(), String> {
    let root = tempfile::tempdir().map_err(|error| error.to_string())?;
    let ledger = Path::new("target/ripr/reports/gap-decision-ledger.json");
    let cwd = "O'Brien's [API]";
    let file = format!("{cwd}/test_prices.py");
    let name = "test_total";
    let raw = crate::domain::python_pytest_verify_display_for("python", &file, name, true)
        .ok_or("no root command")?;
    let mut record = gap_record(true);
    record.language = "python".into();
    record.project_verify = Some(
        serde_json::from_value(serde_json::json!({
            "cwd": cwd, "program": "python", "args": ["-m", "pytest", "test_prices.py::test_total"],
        }))
        .map_err(|error| error.to_string())?,
    );
    record.verification_commands = vec![raw.clone()];
    let repair = record.repair_route.as_mut().ok_or("missing test repair")?;
    repair.target_file = Some(file);
    repair.related_test = Some(name.into());
    let project = root.path().join(cwd);
    fs::create_dir(&project).map_err(|error| error.to_string())?;
    let render = |record: &GapRecord| {
        gap_record_diagnostic_data_with_causal(root.path(), ledger, record, None)
    };
    let data = render(&record);
    let expected = crate::agent::loop_commands::root_path_display(
        &project.canonicalize().map_err(|error| error.to_string())?,
    );
    assert_eq!(data["project_verify"]["cwd"], expected);
    assert_eq!(
        data["project_verify"]["args"],
        serde_json::json!(["-m", "pytest", "test_prices.py::test_total"])
    );
    assert!(data["project_verify"]["shells"]["powershell"].is_string());
    assert!(data["project_verify"]["shells"]["bash"].is_string());
    assert!(data.get("verify_cwd").is_none());
    assert_eq!(record.verification_commands, [raw]);
    fs::remove_dir(project).map_err(|error| error.to_string())?;
    assert!(render(&record).get("project_verify").is_none());
    Ok(())
}

/// #15500: a nested Python project's verify command is spelled relative to
/// the record's `verify_cwd`. The copy payload binds it to that directory, or
/// carries nothing when the directory is not confined under the root; a
/// root-level record (no `verify_cwd`) keeps its previous payload exactly.
#[test]
fn nested_python_gap_clipboard_runs_from_the_project_directory() -> Result<(), String> {
    let root = temp_gap_root()?;
    let result = (|| {
        let ledger = Path::new("target/ripr/reports/gap-decision-ledger.json");
        let command = "python -m unittest tests.test_price.TestPrice.test_discount";
        let mut record = gap_record(true);
        record.language = "python".to_string();
        record.verification_commands = vec![command.to_string()];
        let root_level = gap_record_diagnostic_data_with_causal(&root, ledger, &record, None);
        if root_level.get("verify_cwd").is_some()
            || root_level.get("verify_command_clipboard").is_some()
        {
            return Err(format!("root-level record changed shape: {root_level}"));
        }

        fs::create_dir_all(root.join("py"))
            .map_err(|err| format!("create nested project failed: {err}"))?;
        record.verify_cwd = Some("py".to_string());
        let nested = gap_record_diagnostic_data_with_causal(&root, ledger, &record, None);
        let project = root
            .join("py")
            .canonicalize()
            .map_err(|err| format!("canonicalize nested project failed: {err}"))?;
        let clipboard = nested["verify_command_clipboard"]
            .as_str()
            .ok_or_else(|| format!("nested record carried no clipboard: {nested}"))?;
        // The command forms spell the directory as `human_path` displays it:
        // forward slashes and no Windows verbatim prefix (#18384).
        let project = crate::output::path::human_path(&project);
        if nested["verify_cwd"] != "py"
            || !clipboard.contains(&project)
            || !clipboard.ends_with(&format!("&& {command})"))
        {
            return Err(format!("clipboard does not run from py: {nested}"));
        }

        record.verify_cwd = Some("absent".to_string());
        let unconfined = gap_record_diagnostic_data_with_causal(&root, ledger, &record, None);
        if unconfined["verify_cwd"] != "absent"
            || unconfined.get("verify_command_clipboard").is_some()
        {
            return Err(format!(
                "an unconfined directory must withhold the clipboard: {unconfined}"
            ));
        }
        Ok(())
    })();
    fs::remove_dir_all(&root)
        .map_err(|err| format!("remove temp root {} failed: {err}", root.display()))?;
    result
}
