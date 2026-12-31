//! #18070: a clean open of an unchanged Python or TypeScript file after the
//! first analysis adopts the committed snapshot's basis, while a file that
//! may postdate that analysis, or an open during an in-flight refresh, keeps
//! its refresh.

use super::*;
use tower_lsp_server::LspService;
use tower_lsp_server::ls_types::{DidOpenTextDocumentParams, TextDocumentItem};

struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temp_root(name: &str) -> Result<TempRoot, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("ripr-{name}-{}-{stamp}", std::process::id()));
    fs::create_dir_all(root.join("tests")).map_err(|err| format!("create root: {err}"))?;
    Ok(TempRoot(root))
}

/// A committed snapshot of `root` whose analysis started at
/// `analysis_started` (generated one second later).
fn commit_snapshot(
    backend: &Backend,
    root: &Path,
    analysis_started: std::time::SystemTime,
) -> Result<(), String> {
    let mut refresh = super::super::state::RefreshMetadata::generated_now();
    refresh.generated_at = analysis_started + Duration::from_secs(1);
    refresh.record_duration(Duration::from_secs(1));
    let snapshot = AnalysisSnapshot {
        root: root.to_path_buf(),
        rust_consumed_sources: Default::default(),
        input_identity: None,
        analyzed_head: None,
        base: Some("origin/main".to_string()),
        mode: crate::app::Mode::Draft,
        refresh,
        findings: Vec::new(),
        analysis_outcome: None,
        diagnostic_profile: crate::config::LspDiagnosticProfile::Full,
        classified_seams: Vec::new(),
        repair_card_candidate_seams: None,
        gap_artifacts: Vec::new(),
        gap_artifact_rejections: Vec::new(),
        harness_facts: super::super::state::HarnessFactsOnSnapshot::NotRegistered,
        diagnostics_by_uri: BTreeMap::new().into(),
        diagnostic_uri_index: None,
        delivery_selection: None,
        seams_deferred: false,
        seam_inventory_on_full_refresh: false,
        partial_scope: None,
        component_outcomes: Vec::new(),
        out_of_scope_test_file_findings: 0,
        owner_opt_out_findings: 0,
        unavailable_adapter: super::super::state::UnavailableAdapterCoverage::default(),
        untracked_routed_paths: Vec::new(),
        open_untracked_paths: Default::default(),
        language_view: None,
        rust_diagnostic_origins: Default::default(),
        start_here: None,
    };
    let mut latest = backend
        .latest_analysis
        .lock()
        .map_err(|err| format!("latest analysis lock: {err}"))?;
    *latest = Some(Arc::new(snapshot));
    Ok(())
}

/// Write `relative` under `root` and open it clean; returns its URI after
/// checking the open entered the never-analyzed quarantine.
fn open_clean(backend: &Backend, root: &Path, relative: &str) -> Result<Uri, String> {
    let path = root.join(relative);
    let text = format!("# {relative}\n");
    fs::write(&path, &text).map_err(|err| format!("write {relative}: {err}"))?;
    let uri = super::super::uri::file_uri_for_path(&path)
        .map_err(|err| format!("file URI for {relative}: {err}"))?;
    let Some((uri, transition)) = backend.open_document(DidOpenTextDocumentParams {
        text_document: TextDocumentItem::new(uri, "python".to_string(), 1, text),
    }) else {
        return Err(format!("open {relative} failed"));
    };
    if transition != QuarantineTransition::Entered {
        return Err(format!(
            "SETUP: {relative} must open quarantined as never analyzed"
        ));
    }
    Ok(uri)
}

#[test]
fn non_rust_clean_open_adopts_only_bytes_older_than_the_idle_analysis() -> Result<(), String> {
    let root = temp_root("non-rust-clean-open")?;
    let root_path = root.0.clone();
    let (service, _socket) = LspService::new(|client| Backend::new(client, root_path.clone()));
    let backend = service.inner();

    // Files written now predate an analysis that starts a minute from now.
    commit_snapshot(
        backend,
        &root.0,
        std::time::SystemTime::now() + Duration::from_secs(60),
    )?;
    let unchanged = open_clean(backend, &root.0, "tests/test_utils.py")?;
    if backend.adopt_committed_snapshot_for_clean_open(&unchanged) != CleanOpenAdoption::Adopted
        || backend.opened_file_differs_from_committed_snapshot(&unchanged)
    {
        return Err("an unchanged Python file must adopt the basis and skip the refresh".into());
    }

    // An in-flight refresh may not cover a later open: no adoption, and the
    // open keeps its refresh.
    let in_flight = open_clean(backend, &root.0, "tests/test_in_flight.py")?;
    let RefreshDecision::Start(active) = backend.refresh.scheduler.request(
        root.0.clone(),
        LspAnalysisConfig::default(),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    ) else {
        return Err("SETUP: the refresh must start".into());
    };
    if backend.adopt_committed_snapshot_for_clean_open(&in_flight)
        != CleanOpenAdoption::RefusedDuringRefresh
        || !backend.opened_file_differs_from_committed_snapshot(&in_flight)
    {
        return Err("an open during an in-flight refresh must keep its refresh".into());
    }
    // A non-analyzed file type opened during that refresh needs none.
    let in_flight_notes = open_clean(backend, &root.0, "IN_FLIGHT.md")?;
    if backend.adopt_committed_snapshot_for_clean_open(&in_flight_notes)
        != CleanOpenAdoption::Refused
    {
        return Err("a Markdown open during a refresh must not keep its own refresh".into());
    }
    if !backend.refresh.scheduler.cancel(&active) {
        return Err("SETUP: the refresh must cancel".into());
    }

    // Files written now postdate an analysis that started a minute ago.
    commit_snapshot(
        backend,
        &root.0,
        std::time::SystemTime::now() - Duration::from_secs(60),
    )?;
    let fresh = open_clean(backend, &root.0, "tests/test_fresh.py")?;
    if backend.adopt_committed_snapshot_for_clean_open(&fresh) != CleanOpenAdoption::Refused
        || !backend.opened_file_differs_from_committed_snapshot(&fresh)
    {
        return Err("a file newer than the analysis must stay quarantined and refresh".into());
    }

    // A non-analyzed file type never asks for a refresh.
    let notes = open_clean(backend, &root.0, "NOTES.md")?;
    if backend.opened_file_differs_from_committed_snapshot(&notes) {
        return Err("a Markdown open must not request a refresh".into());
    }
    Ok(())
}
