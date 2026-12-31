#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use crate::analysis_outcome::{
    AnalysisIdentity, AnalysisOutcome, AnalysisOutcomeCounts, AnalysisOutcomeKind,
};
use crate::lsp::hover::{NoEvidenceState, hover_response_without_evidence};
use std::path::PathBuf;
use tower_lsp_server::LspService;
use tower_lsp_server::ls_types::{Hover, HoverContents};

#[test]
fn pull_delivery_disclosure_logs_once_per_snapshot_identity() {
    let (service, _socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
    let backend = service.inner();
    assert!(
        backend.mark_pull_delivery_disclosed("identity-a"),
        "first pull of a selection discloses"
    );
    assert!(
        !backend.mark_pull_delivery_disclosed("identity-a"),
        "repeated pulls of the same committed selection stay silent (#9604 finding 35)"
    );
    assert!(
        backend.mark_pull_delivery_disclosed("identity-b"),
        "a new snapshot identity discloses again"
    );
    assert!(
        !backend.mark_pull_delivery_disclosed("identity-b"),
        "the new identity dedups too"
    );
}

/// #12416: the empty-scope disclosure dedups per sentence — a
/// byte-identical repeated empty scope discloses once, a changed
/// sentence (new outcome kind or base) discloses again, and a populated
/// scope clears the state so a later empty scope discloses again. The
/// decision seam mirrors `log_component_degradations` (#1997).
#[test]
fn scope_disclosure_dedups_per_sentence_and_recovers_after_a_populated_scope() {
    let (service, _socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
    let backend = service.inner();
    let empty = Some("no base was passed, so the default base was used; nothing was analyzed. Set the analysis base".to_string());
    let renamed = Some("the committed diff against requested base `origin/main` holds no analyzable behavior change. Set the analysis base".to_string());
    assert!(
        backend.scope_disclosure_should_log(&empty),
        "the first empty scope discloses"
    );
    assert!(
        !backend.scope_disclosure_should_log(&empty),
        "an identical repeated empty scope stays silent"
    );
    assert!(
        backend.scope_disclosure_should_log(&renamed),
        "a changed scope sentence discloses again"
    );
    assert!(
        !backend.scope_disclosure_should_log(&None),
        "a populated scope discloses nothing"
    );
    assert!(
        backend.scope_disclosure_should_log(&empty),
        "a later empty scope discloses again after the scope recovered"
    );
}

#[test]
fn committed_selection_identity_comes_from_the_snapshot() -> Result<(), String> {
    // The dedup key is the committed selection's input identity, so two
    // snapshots over different inputs disclose independently even when
    // their budget outcomes are identical.
    let first = crate::lsp::state::AnalysisSnapshot {
        input_identity: Some(
            crate::lsp::input_identity::LspAnalysisInputIdentity::from_refresh_inputs(
                PathBuf::from("/workspace"),
                1,
                &crate::lsp::config::LspAnalysisConfig::default(),
            ),
        ),
        ..snapshot_fixture()?
    };
    let second = crate::lsp::state::AnalysisSnapshot {
        input_identity: Some(
            crate::lsp::input_identity::LspAnalysisInputIdentity::from_refresh_inputs(
                PathBuf::from("/workspace"),
                2,
                &crate::lsp::config::LspAnalysisConfig::default(),
            ),
        ),
        ..snapshot_fixture()?
    };
    let first_identity = first
        .input_identity_id()
        .ok_or_else(|| "fixture snapshot must carry an input identity".to_string())?;
    let second_identity = second
        .input_identity_id()
        .ok_or_else(|| "fixture snapshot must carry an input identity".to_string())?;
    assert_ne!(
        first_identity, second_identity,
        "distinct refresh inputs must produce distinct dedup identities"
    );
    Ok(())
}

#[test]
fn hover_state_helpers_reflect_the_session() -> Result<(), String> {
    // #9604 finding 32: the no-evidence hover's state and language
    // inputs track the session — nothing committed yet, then a committed
    // snapshot; the configured default analyzes Rust.
    let (service, _socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
    let backend = service.inner();
    assert_eq!(
        backend.no_evidence_state(),
        NoEvidenceState::NotAnalyzed,
        "a fresh session has no committed analysis"
    );
    assert_eq!(
        backend.configured_language_labels(),
        vec!["Rust".to_string()],
        "the default session configuration analyzes Rust"
    );
    backend
        .refresh_plan(crate::lsp::diagnostics::WorkspaceDiagnostics {
            snapshot: snapshot_fixture()?,
            batches: Vec::new(),
        })
        .ok_or_else(|| "expected committed snapshot".to_string())?;
    assert_eq!(
        backend.no_evidence_state(),
        NoEvidenceState::Analyzed,
        "a committed snapshot flips the analyzed state"
    );
    Ok(())
}

fn hover_text_of(hover: &Hover) -> Result<String, String> {
    match &hover.contents {
        HoverContents::Markup(markup) => Ok(markup.value.clone()),
        other => Err(format!("expected markup hover, got {other:?}")),
    }
}

fn no_changes_snapshot() -> Result<crate::lsp::state::AnalysisSnapshot, String> {
    let mut snapshot = snapshot_fixture()?;
    snapshot.analysis_outcome = Some(AnalysisOutcome::new(
        AnalysisOutcomeKind::NoChangedLines,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts::default(),
        Vec::new(),
    )?);
    Ok(snapshot)
}

fn no_scope_snapshot(
    kind: AnalysisOutcomeKind,
    counts: AnalysisOutcomeCounts,
) -> Result<crate::lsp::state::AnalysisSnapshot, String> {
    let mut snapshot = snapshot_fixture()?;
    snapshot.analysis_outcome = Some(
        AnalysisOutcome::new(kind, AnalysisIdentity::default(), counts, Vec::new())
            .map_err(|error| format!("{kind:?} fixture: {error}"))?,
    );
    Ok(snapshot)
}

fn commit(backend: &Backend, snapshot: crate::lsp::state::AnalysisSnapshot) -> Result<(), String> {
    backend
        .refresh_plan(crate::lsp::diagnostics::WorkspaceDiagnostics {
            snapshot,
            batches: Vec::new(),
        })
        .map(|_| ())
        .ok_or_else(|| "expected committed snapshot".to_string())
}

fn rendered(backend: &Backend) -> Result<String, String> {
    hover_text_of(&hover_response_without_evidence(
        backend.no_evidence_state(),
        &backend.configured_language_labels(),
    ))
}

#[test]
fn no_evidence_hover_says_analysis_is_in_progress_only_while_an_attempt_runs() -> Result<(), String>
{
    // #11253: with no snapshot, a queued or running attempt means the
    // result is on its way; an idle session keeps "not analyzed yet".
    let (service, _socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
    let backend = service.inner();
    for state in [AnalysisAttemptState::Queued, AnalysisAttemptState::Running] {
        backend.set_analysis_attempt_state_for_test(state);
        assert_eq!(backend.no_evidence_state(), NoEvidenceState::Analyzing);
        let text = rendered(backend)?;
        assert!(text.contains("analysis is in progress"), "{text}");
        assert!(text.contains("will appear"), "{text}");
        assert!(!text.contains("has not analyzed"), "{text}");
        assert!(
            !text.contains("ripr.refresh"),
            "no action is requested: {text}"
        );
    }
    backend.set_analysis_attempt_state_for_test(AnalysisAttemptState::Failed);
    assert_eq!(backend.no_evidence_state(), NoEvidenceState::NotAnalyzed);
    let idle = rendered(backend)?;
    assert!(
        idle.contains("has not analyzed this workspace yet"),
        "{idle}"
    );
    assert!(!idle.contains("in progress"), "{idle}");
    Ok(())
}

#[test]
fn no_evidence_hover_reports_a_clean_workspace_only_for_no_changed_lines() -> Result<(), String> {
    // #11253: `no_changed_lines` names the base and says there is nothing
    // to grade; a snapshot without that outcome keeps the generic text.
    let (service, _socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
    let backend = service.inner();
    commit(backend, no_changes_snapshot()?)?;
    let clean = rendered(backend)?;
    assert!(
        clean.contains(
            "found no changed lines against the base ref `origin/main` at its last analysis"
        ),
        "{clean}"
    );
    assert!(clean.contains("nothing to grade"), "{clean}");
    // A committed snapshot outranks an attempt in flight or a failed one;
    // the statement is scoped to the last analysis.
    for state in [
        AnalysisAttemptState::Queued,
        AnalysisAttemptState::Running,
        AnalysisAttemptState::Failed,
    ] {
        backend.set_analysis_attempt_state_for_test(state);
        let text = rendered(backend)?;
        assert!(text.contains("at its last analysis"), "{text}");
        assert!(!text.contains("in progress"), "{text}");
    }

    let (service, _socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
    let backend = service.inner();
    commit(backend, snapshot_fixture()?)?;
    assert_eq!(backend.no_evidence_state(), NoEvidenceState::Analyzed);
    assert_eq!(rendered(backend)?, crate::lsp::HOVER_TEXT);
    Ok(())
}

/// #12416: the first hover a curious user tries must not dead-end in the
/// generic CLI advice when the committed analysis analyzed nothing. A
/// `no_scope` (or `no_behavioral_candidates`) session renders the
/// not-all-clear sentence with the set-a-base recovery; the genuinely
/// analyzed Rust-only arm above stays byte-identical `HOVER_TEXT`.
#[test]
fn no_evidence_hover_names_an_empty_scope_instead_of_generic_advice() -> Result<(), String> {
    for (kind, counts) in [
        (
            AnalysisOutcomeKind::NoScope,
            AnalysisOutcomeCounts::default(),
        ),
        (
            AnalysisOutcomeKind::NoBehavioralCandidates,
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 2,
                ..AnalysisOutcomeCounts::default()
            },
        ),
    ] {
        let (service, _socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
        let backend = service.inner();
        commit(backend, no_scope_snapshot(kind, counts)?)?;
        let text = rendered(backend)?;
        assert!(
            text.contains("not an all-clear"),
            "{kind:?} hover must say this is not an all-clear: {text}"
        );
        assert!(
            text.contains("baseRef"),
            "{kind:?} hover must name the base recovery route: {text}"
        );
        assert_ne!(
            text,
            crate::lsp::HOVER_TEXT,
            "{kind:?} hover must not fall back to the generic advice"
        );
    }

    // The default session requests no base, so the sentence names the
    // default-base cause; a configured base is named instead.
    let (service, _socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
    let backend = service.inner();
    backend.set_analysis_config(requested_base_config());
    commit(
        backend,
        no_scope_snapshot(
            AnalysisOutcomeKind::NoScope,
            AnalysisOutcomeCounts::default(),
        )?,
    )?;
    let text = rendered(backend)?;
    assert!(
        text.contains("origin/main"),
        "a requested base must be named: {text}"
    );
    Ok(())
}

fn snapshot_fixture() -> Result<crate::lsp::state::AnalysisSnapshot, String> {
    // Empty evidence keeps the fixture consistent (`is_consistent` ties
    // the diagnostic count to findings, seams, gaps, and scope guards);
    // these tests only need a committed snapshot identity.
    let diagnostics_by_uri = std::collections::BTreeMap::new();
    Ok(crate::lsp::state::AnalysisSnapshot {
        root: PathBuf::from("/workspace"),
        rust_consumed_sources: Default::default(),
        input_identity: None,
        analyzed_head: None,
        base: Some("origin/main".to_string()),
        mode: crate::app::Mode::Draft,
        refresh: crate::lsp::state::RefreshMetadata::generated_now(),
        findings: Vec::new(),
        analysis_outcome: None,
        diagnostic_profile: crate::config::LspDiagnosticProfile::Full,
        classified_seams: Vec::new(),
        repair_card_candidate_seams: None,
        gap_artifacts: Vec::new(),
        gap_artifact_rejections: Vec::new(),
        harness_facts: crate::lsp::state::HarnessFactsOnSnapshot::NotRegistered,
        diagnostics_by_uri: diagnostics_by_uri.into(),
        diagnostic_uri_index: None,
        delivery_selection: None,
        seams_deferred: false,
        seam_inventory_on_full_refresh: false,
        partial_scope: None,
        component_outcomes: Vec::new(),
        out_of_scope_test_file_findings: 0,
        owner_opt_out_findings: 0,
        unavailable_adapter: crate::lsp::state::UnavailableAdapterCoverage::default(),
        untracked_routed_paths: Vec::new(),
        open_untracked_paths: Default::default(),
        language_view: None,
        rust_diagnostic_origins: Default::default(),
        start_here: None,
    })
}

/// A session configuration that names a requested base, for the
/// requested-base hover control.
fn requested_base_config() -> crate::lsp::config::LspAnalysisConfig {
    crate::lsp::config::LspAnalysisConfig {
        base_ref: Some("origin/main".to_string()),
        ..crate::lsp::config::LspAnalysisConfig::default()
    }
}

/// #17338: once an analysis committed, a position with no ripr evidence gets
/// no hover rather than the generic CLI pointer, which an editor would show
/// under every other hover on every line. A hover that carries a fact is
/// kept: here, a file outside the analyzed root.
#[test]
fn a_position_without_evidence_gets_no_generic_hover() -> Result<(), String> {
    let root = PathBuf::from("/workspace");
    let (service, _socket) = LspService::new(|client| Backend::new(client, root.clone()));
    let backend = service.inner();
    backend.set_workspace_root_authority(WorkspaceRootAuthority::selected(root));
    commit(backend, snapshot_fixture()?)?;
    assert_eq!(backend.no_evidence_state(), NoEvidenceState::Analyzed);
    let inside = "file:///workspace/src/lib.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("uri: {err}"))?;
    assert_eq!(backend.informative_hover_without_evidence(&inside), None);
    let outside = "file:///elsewhere/src/lib.rs"
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("uri: {err}"))?;
    let kept = backend
        .informative_hover_without_evidence(&outside)
        .ok_or_else(|| "a file outside the root keeps its hover".to_string())?;
    assert!(hover_text_of(&kept)?.contains("outside the analyzed workspace root"));
    Ok(())
}
