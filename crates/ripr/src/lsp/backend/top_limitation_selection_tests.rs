#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use crate::analysis::{PartialDiffScope, PartialDiffStopReason};
use crate::analysis_outcome::{
    AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
    AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};
use crate::lsp::state::RefreshMetadata;
use tower_lsp_server::LspService;

fn incomplete_outcome(finding_count: u64) -> Result<AnalysisOutcome, String> {
    let limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::UnresolvedConflictMarkers,
        AnalysisStage::DiffParse,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::ResolveConflicts,
            "resolve conflict markers before retrying analysis",
        )?,
    )
    .with_path("src/lib.rs")?
    .with_affected_items(1)?;
    AnalysisOutcome::new(
        AnalysisOutcomeKind::UnsupportedInput,
        AnalysisIdentity {
            input_identity: Some("sha256:lsp-fixture".to_string()),
            ..AnalysisIdentity::default()
        },
        AnalysisOutcomeCounts {
            candidate_line_count: finding_count,
            finding_count,
            ..AnalysisOutcomeCounts::default()
        },
        vec![limitation],
    )
}

fn snapshot_for_outcome(
    outcome: AnalysisOutcome,
    partial_scope: Option<PartialDiffScope>,
) -> AnalysisSnapshot {
    AnalysisSnapshot {
        root: PathBuf::from("C:").join("repo"),
        rust_consumed_sources: Default::default(),
        input_identity: None,
        analyzed_head: None,
        base: Some("main".to_string()),
        mode: crate::app::Mode::Draft,
        refresh: RefreshMetadata::default(),
        findings: Vec::new(),
        analysis_outcome: Some(outcome),
        diagnostic_profile: LspDiagnosticProfile::Full,
        classified_seams: Vec::new(),
        repair_card_candidate_seams: None,
        gap_artifacts: Vec::new(),
        gap_artifact_rejections: Vec::new(),
        harness_facts: crate::lsp::state::HarnessFactsOnSnapshot::NotRegistered,
        diagnostics_by_uri: BTreeMap::new().into(),
        diagnostic_uri_index: None,
        delivery_selection: None,
        seams_deferred: false,
        seam_inventory_on_full_refresh: false,
        partial_scope,
        component_outcomes: Vec::new(),
        out_of_scope_test_file_findings: 0,
        owner_opt_out_findings: 0,
        unavailable_adapter: crate::lsp::state::UnavailableAdapterCoverage::default(),
        untracked_routed_paths: Vec::new(),
        open_untracked_paths: Default::default(),
        language_view: None,
        rust_diagnostic_origins: Default::default(),
        start_here: None,
    }
}

fn partial_scope_fixture() -> PartialDiffScope {
    PartialDiffScope {
        run_status: PartialDiffScope::RUN_STATUS.to_string(),
        diff_identity: "sha256:diff".to_string(),
        file_budget: 1,
        line_budget: 10,
        budget_disclosures: Vec::new(),
        selected_files: vec!["src/lib.rs".to_string()],
        unselected_files: vec!["src/mod_cap.rs".to_string()],
        selected_changed_lines: 4,
        uninspected_files_lower_bound: 2,
        uninspected_changed_lines_lower_bound: 6,
        stop_reason: PartialDiffStopReason::FileBudget,
        next_file_changed_lines: Some(3),
        whole_diff_budgets: None,
        over_limit_files: Vec::new(),
        line_budget_limits: Vec::new(),
        partition_identity: "sha256:partition".to_string(),
    }
}

#[test]
fn top_gap_artifact_rejection_is_order_independent() {
    use super::super::gap_artifacts::GapArtifactRejection;

    let first_order = vec![
        GapArtifactRejection::WrongRoot("/workspace/other".to_string()),
        GapArtifactRejection::DisabledLanguage("typescript".to_string()),
    ];
    let second_order = vec![
        GapArtifactRejection::DisabledLanguage("typescript".to_string()),
        GapArtifactRejection::WrongRoot("/workspace/other".to_string()),
    ];

    let selected = |rejections: &[GapArtifactRejection]| {
        top_gap_artifact_rejection(rejections)
            .map(|rejection| (rejection.as_str(), limitation_sample_sources(rejection)))
    };
    let expected = ("disabled_language", vec!["typescript".to_string()]);

    assert_eq!(selected(&first_order), Some(expected.clone()));
    assert_eq!(selected(&second_order), Some(expected));
}

#[test]
fn top_limitation_retains_typed_incomplete_outcome() -> Result<(), String> {
    let repo_root = PathBuf::from("C:").join("repo");
    let repo_root_text = repo_root.to_string_lossy().to_string();
    let snapshot = snapshot_for_outcome(incomplete_outcome(0)?, None);
    let snapshot = AnalysisSnapshot {
        root: repo_root.clone(),
        rust_consumed_sources: Default::default(),
        ..snapshot
    };
    let health = AnalysisHealth {
        state: AnalysisAttemptState::Succeeded,
        snapshot_id: Some("snapshot:lsp-fixture".to_string()),
        snapshot_run_status: Some("limited_incomplete_input".to_string()),
        ..AnalysisHealth::default()
    };
    let authority = WorkspaceRootAuthority::selected(repo_root.clone());
    let value = top_limitation_dto(&health, Some(&snapshot), &authority).into_json();

    assert_eq!(value["status"], "analysis_outcome_incomplete");
    assert_eq!(value["selected_count"], 1);
    assert_eq!(value["total_count"], 1);
    assert_eq!(value["limitation_category"], "unsupported_input");
    assert_eq!(value["run_status"], "limited_incomplete_input");
    assert_eq!(value["analysis_outcome"]["kind"], "unsupported_input");
    assert_eq!(
        value["analysis_outcome"]["limitations"][0]["recovery"]["kind"],
        "resolve_conflicts"
    );
    assert!(
        !value["analysis_outcome"]
            .to_string()
            .contains(&repo_root_text)
    );

    let (service, _socket) = LspService::new(|client| Backend::new(client, repo_root));
    let backend = service.inner();
    *backend
        .latest_analysis
        .lock()
        .map_err(|error| format!("latest analysis lock poisoned: {error}"))? =
        Some(std::sync::Arc::new(snapshot));
    let analysis_status = backend.analysis_status_payload_for_health(&health);
    assert_eq!(analysis_status["run_status"], "limited_incomplete_input");
    assert_eq!(
        analysis_status["analysis_outcome"]["kind"],
        "unsupported_input"
    );
    Ok(())
}

/// #5276: under the actionable profile a live `static_unknown` finding
/// is withheld from every diagnostic/listing surface while
/// `analysis_outcome.finding_count` reports it. The status payload must
/// name the withholding — count, classes, and the
/// `diagnostic_profile = "full"` recovery route — so an agent can tell
/// "no findings" from "withheld by profile" on the wire.
#[test]
fn analysis_status_discloses_withheld_unknown_findings_with_full_route() -> Result<(), String> {
    let repo_root = PathBuf::from("C:").join("repo");
    let mut unknown = crate::lsp::tests::sample_finding();
    unknown.class = crate::domain::ExposureClass::StaticUnknown;
    // A member of an unpublished canonical group counts too: the group's
    // unknown-class primary is not visible, so neither member is served
    // anywhere (PR #5452 review).
    let mut grouped_unknown = unknown.clone();
    grouped_unknown.id = "probe:pricing:99:predicate".to_string();
    grouped_unknown.canonical_gap = Some(crate::lsp::tests::sample_canonical_gap());
    let mut snapshot = snapshot_for_outcome(incomplete_outcome(2)?, None);
    snapshot.findings = vec![unknown, grouped_unknown];
    snapshot.diagnostic_profile = LspDiagnosticProfile::Actionable;
    let health = AnalysisHealth {
        state: AnalysisAttemptState::Succeeded,
        snapshot_id: Some("snapshot:lsp-fixture".to_string()),
        ..AnalysisHealth::default()
    };
    let (service, _socket) = LspService::new(|client| Backend::new(client, repo_root.clone()));
    let backend = service.inner();
    *backend
        .latest_analysis
        .lock()
        .map_err(|error| format!("latest analysis lock poisoned: {error}"))? =
        Some(std::sync::Arc::new(snapshot));
    let payload = backend.analysis_status_payload_for_health(&health);
    let withheld = &payload["withheld_findings"];
    assert_eq!(withheld["count"], 2, "{payload:#}");
    assert_eq!(withheld["classes"], serde_json::json!(["static_unknown"]));
    assert!(
        withheld["recovery_route"]
            .as_str()
            .is_some_and(|route| route.contains("diagnosticProfile")),
        "the disclosure must name the full-profile escape hatch: {withheld}"
    );

    // The same findings under the full profile withhold nothing: a
    // present zero-count entry, no route.
    let (full_service, _full_socket) =
        LspService::new(|client| Backend::new(client, repo_root.clone()));
    let full_backend = full_service.inner();
    let mut full_snapshot = snapshot_for_outcome(incomplete_outcome(1)?, None);
    full_snapshot.diagnostic_profile = LspDiagnosticProfile::Full;
    *full_backend
        .latest_analysis
        .lock()
        .map_err(|error| format!("latest analysis lock poisoned: {error}"))? =
        Some(std::sync::Arc::new(full_snapshot));
    let full_payload = full_backend.analysis_status_payload_for_health(&health);
    assert_eq!(
        full_payload["withheld_findings"]["count"], 0,
        "{full_payload:#}"
    );
    assert_eq!(
        full_payload["withheld_findings"]["recovery_route"],
        serde_json::Value::Null
    );

    // No snapshot at all: the disclosure is absent, not zero.
    let (empty_service, _empty_socket) = LspService::new(|client| Backend::new(client, repo_root));
    let empty_payload = empty_service
        .inner()
        .analysis_status_payload_for_health(&health);
    assert_eq!(
        empty_payload["withheld_findings"],
        serde_json::Value::Null,
        "{empty_payload:#}"
    );
    Ok(())
}

#[test]
fn partial_scope_precedes_incomplete_outcome_and_retains_it() -> Result<(), String> {
    let snapshot = snapshot_for_outcome(incomplete_outcome(0)?, Some(partial_scope_fixture()));
    let health = AnalysisHealth {
        snapshot_id: Some("snapshot:lsp-fixture".to_string()),
        snapshot_run_status: Some(PartialDiffScope::RUN_STATUS.to_string()),
        state: AnalysisAttemptState::Succeeded,
        ..AnalysisHealth::default()
    };
    let authority = WorkspaceRootAuthority::selected(PathBuf::from("C:").join("repo"));
    let value = top_limitation_dto(&health, Some(&snapshot), &authority).into_json();

    assert_eq!(value["status"], "limited_partial_scope");
    assert_eq!(value["run_status"], "limited_partial_scope");
    assert_eq!(value["analysis_outcome"]["kind"], "unsupported_input");
    assert!(
        value["why_not_actionable"]
            .as_str()
            .is_some_and(|text| text.contains("at least 2 changed file(s)"))
    );
    let why = value["why_not_actionable"].as_str().unwrap_or_default();
    assert!(
        why.contains("raise RIPR_PARTIAL_DIFF_FILE_BUDGET to at least 2, then re-run"),
        "the LSP limitation must name the stopping budget and its size: {why}"
    );
    assert!(!why.contains("and/or"), "no generic budget wording: {why}");
    Ok(())
}

#[test]
fn partial_scope_with_no_known_uninspected_files_never_says_at_least_zero() -> Result<(), String> {
    let mut scope = partial_scope_fixture();
    scope.uninspected_files_lower_bound = 0;
    scope.uninspected_changed_lines_lower_bound = 0;
    scope.stop_reason = PartialDiffStopReason::LineBudgetExceededOnFirstFile;
    scope.selected_changed_lines = 14;
    scope.next_file_changed_lines = None;
    let snapshot = snapshot_for_outcome(incomplete_outcome(0)?, Some(scope));
    let health = AnalysisHealth {
        snapshot_id: Some("snapshot:lsp-fixture".to_string()),
        snapshot_run_status: Some(PartialDiffScope::RUN_STATUS.to_string()),
        state: AnalysisAttemptState::Succeeded,
        ..AnalysisHealth::default()
    };
    let authority = WorkspaceRootAuthority::selected(PathBuf::from("C:").join("repo"));
    let value = top_limitation_dto(&health, Some(&snapshot), &authority).into_json();

    assert_eq!(value["status"], "limited_partial_scope");
    let why = value["why_not_actionable"].as_str().unwrap_or_default();
    assert!(!why.contains("at least 0"), "{why}");
    assert!(
        why.contains("every changed file ripr's language adapters read was selected, but the budget was exceeded"),
        "{why}"
    );
    assert!(
        why.contains("raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 14, then re-run"),
        "a first-file line stop names the line budget first: {why}"
    );
    Ok(())
}

#[test]
fn failed_retained_snapshot_retains_typed_incomplete_outcome() -> Result<(), String> {
    let snapshot = snapshot_for_outcome(incomplete_outcome(0)?, None);
    let health = AnalysisHealth {
        snapshot_id: Some("snapshot:lsp-fixture".to_string()),
        snapshot_run_status: Some("limited_incomplete_input".to_string()),
        state: AnalysisAttemptState::Failed,
        ..AnalysisHealth::default()
    };
    let authority = WorkspaceRootAuthority::selected(PathBuf::from("C:").join("repo"));
    let value = top_limitation_dto(&health, Some(&snapshot), &authority).into_json();

    assert_eq!(value["status"], "analysis_failed_retained_snapshot");
    assert_eq!(value["analysis_outcome"]["kind"], "unsupported_input");
    Ok(())
}

#[test]
fn stale_snapshot_retains_typed_incomplete_outcome() -> Result<(), String> {
    let snapshot = snapshot_for_outcome(incomplete_outcome(0)?, None);
    let health = AnalysisHealth {
        snapshot_id: Some("snapshot:lsp-fixture".to_string()),
        snapshot_run_status: Some("stale".to_string()),
        state: AnalysisAttemptState::Succeeded,
        ..AnalysisHealth::default()
    };
    let authority = WorkspaceRootAuthority::selected(PathBuf::from("C:").join("repo"));
    let value = top_limitation_dto(&health, Some(&snapshot), &authority).into_json();

    assert_eq!(value["status"], "snapshot_stale");
    assert_eq!(value["analysis_outcome"]["kind"], "unsupported_input");
    Ok(())
}

#[test]
fn incomplete_outcome_with_findings_does_not_claim_zero_findings() -> Result<(), String> {
    let snapshot = snapshot_for_outcome(incomplete_outcome(2)?, None);
    let health = AnalysisHealth {
        snapshot_id: Some("snapshot:lsp-fixture".to_string()),
        snapshot_run_status: Some("limited_incomplete_input".to_string()),
        state: AnalysisAttemptState::Succeeded,
        ..AnalysisHealth::default()
    };
    let authority = WorkspaceRootAuthority::selected(PathBuf::from("C:").join("repo"));
    let value = top_limitation_dto(&health, Some(&snapshot), &authority).into_json();
    let why_not_actionable = value["why_not_actionable"]
        .as_str()
        .ok_or_else(|| "expected why_not_actionable text".to_string())?;

    assert!(!why_not_actionable.contains("zero findings"));
    assert!(why_not_actionable.contains("reported findings do not make the input complete"));
    assert_eq!(value["analysis_outcome"]["kind"], "unsupported_input");
    Ok(())
}
