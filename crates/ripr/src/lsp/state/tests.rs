#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use tower_lsp_server::ls_types::{Position, Range};

fn digest_of(text: &str) -> String {
    content_digest(text.as_bytes())
}

fn clean_document_state(uri: &Uri, saved_text: &str) -> DocumentState {
    DocumentState {
        uri: uri.clone(),
        path: PathBuf::from("/workspace/src/lib.rs"),
        version: Some(1),
        text: saved_text.to_string(),
        saved_digest: Some(digest_of(saved_text)),
        analyzed_saved_digest: Some(digest_of(saved_text)),
        analyzed_input_identity: Some("input:test".to_string()),
        buffer_authority_unknown: false,
        store_limit_refused: false,
        missing_on_disk: false,
        saved_after_analysis: false,
        quarantine: None,
    }
}

#[test]
fn config_pull_coordinator_coalesces_and_guards_epoch() {
    let pull = ConfigPullCoordinator::default();
    assert_eq!(pull.state(), ConfigPullState::NotApplicable);
    assert!(pull.begin_or_queue(), "first schedule claims the slot");
    assert!(pull.in_flight());
    assert!(!pull.begin_or_queue(), "second schedule only queues");
    assert!(pull.finish_cycle(), "queued re-pull runs once");
    assert!(!pull.finish_cycle(), "then the slot is released");
    assert!(!pull.in_flight());
    assert!(pull.begin_or_queue(), "slot is reusable after release");

    let epoch = pull.epoch();
    pull.bump_epoch();
    assert_ne!(pull.epoch(), epoch, "a bump invalidates in-flight epochs");

    assert_eq!(pull.scope_root(), None);
    pull.set_scope_root(PathBuf::from("/workspace"));
    assert_eq!(pull.scope_root(), Some(PathBuf::from("/workspace")));
    pull.set_state(ConfigPullState::Applied);
    assert_eq!(pull.state(), ConfigPullState::Applied);
}

#[test]
fn analysis_failure_kinds_keep_stable_wire_names() {
    let cases = [
        (AnalysisFailureKind::AnalysisError, "analysis_error"),
        (AnalysisFailureKind::BaseUnresolvable, "base_unresolvable"),
        (AnalysisFailureKind::TaskFailure, "task_failure"),
        (AnalysisFailureKind::RootProjection, "root_projection"),
        (
            AnalysisFailureKind::SnapshotCommitFailure,
            "snapshot_commit_failure",
        ),
        (AnalysisFailureKind::ConfigInvalid, "config_invalid"),
        (AnalysisFailureKind::ConfigPullFailed, "config_pull_failed"),
        (
            AnalysisFailureKind::ConfigPullInvalid,
            "config_pull_invalid",
        ),
        (
            AnalysisFailureKind::SessionStateInconsistent,
            "session_state_inconsistent",
        ),
        (AnalysisFailureKind::DeadlineExceeded, "deadline_exceeded"),
    ];

    for (kind, expected) in cases {
        assert_eq!(kind.as_str(), expected);
    }
}

#[test]
fn quarantine_ledger_owns_digests_and_disclosure_once() -> Result<(), String> {
    let uri = test_uri("file:///workspace/src/lib.rs")?;
    let ledger = QuarantineLedger::default();
    if ledger.saved_content_digest_matches(&uri, "a") {
        return Err("unrecorded digest must not match".to_string());
    }
    ledger.record_saved_content_digest(&uri, "a".to_string(), 5);
    if !ledger.saved_content_digest_matches(&uri, "a")
        || ledger.saved_content_digest_matches(&uri, "b")
    {
        return Err("recorded digest must match only itself".to_string());
    }
    ledger.retain_covered_digests(4);
    if ledger.saved_content_digest_matches(&uri, "a") {
        return Err("digest above covered revision must be dropped".to_string());
    }
    ledger.record_saved_content_digest(&uri, "a".to_string(), 3);
    ledger.retain_covered_digests(4);
    if !ledger.saved_content_digest_matches(&uri, "a") {
        return Err("covered digest must be retained".to_string());
    }
    ledger.forget_saved_content_digest(&uri);
    if ledger.saved_content_digest_matches(&uri, "a") {
        return Err("closed document digest must be forgotten".to_string());
    }

    let mut state = clean_document_state(&uri, "fn saved() {}");
    if ledger.document_quarantine(&uri).is_some()
        || ledger.mark_withdrawal_disclosed(&uri).is_some()
    {
        return Err("unknown document is neither quarantined nor disclosable".to_string());
    }
    state.quarantine = Some(DocumentQuarantine {
        reason: DocumentStalenessReason::InvalidIncrementalChange,
        withdrawal_disclosed: false,
        episode: Arc::new(()),
    });
    ledger
        .documents
        .lock()
        .map_err(|error| format!("documents lock poisoned: {error}"))?
        .documents
        .insert(uri.clone(), state);
    if ledger.document_quarantine(&uri).map(|(_, reason)| reason)
        != Some(DocumentStalenessReason::InvalidIncrementalChange)
    {
        return Err("quarantined document must report its reason".to_string());
    }
    if ledger.mark_withdrawal_disclosed(&uri).is_none()
        || ledger.mark_withdrawal_disclosed(&uri).is_some()
    {
        return Err("withdrawal must disclose exactly once per episode".to_string());
    }
    Ok(())
}

/// #15316: a buffer equal to the recorded saved content that the
/// snapshot did not analyze is not a divergent unsaved buffer; saving
/// again cannot restore it.
#[test]
fn saved_but_unanalyzed_buffer_names_the_saved_content_reason() -> Result<(), String> {
    let uri = test_uri("file:///workspace/src/lib.rs")?;
    let mut state = clean_document_state(&uri, "fn analyzed() {}");
    state.text = "fn reverted() {}".to_string();
    if state.refresh_quarantine() != QuarantineTransition::Entered {
        return Err("a diverging buffer must enter quarantine".to_string());
    }
    if state
        .quarantine
        .as_ref()
        .map(|quarantine| quarantine.reason)
        != Some(DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent)
    {
        return Err("an unsaved buffer keeps the divergent-buffer reason".to_string());
    }
    // A digest seeded without a save (at open, or made stale by an
    // external rewrite) says nothing about which side is newer: the
    // divergent-buffer reason and its save route stay.
    state.saved_digest = Some(digest_of("fn reverted() {}"));
    state.refresh_quarantine();
    if state
        .quarantine
        .as_ref()
        .map(|quarantine| quarantine.reason)
        != Some(DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent)
    {
        return Err("an unsaved digest must keep the divergent-buffer reason".to_string());
    }
    state.saved_after_analysis = true;
    // The held quarantine's reason moves, so the client's marker must be
    // replaced even when diagnostic versions were not negotiated.
    let transition = state.refresh_quarantine();
    if transition != QuarantineTransition::ReasonChanged {
        return Err(format!(
            "a reason move inside a held quarantine must report ReasonChanged: {transition:?}"
        ));
    }
    if state.refresh_quarantine() != QuarantineTransition::Unchanged {
        return Err("recomputing an unchanged reason must stay Unchanged".to_string());
    }
    if state
        .quarantine
        .as_ref()
        .map(|quarantine| quarantine.reason)
        != Some(DocumentStalenessReason::SavedContentNotYetAnalyzed)
    {
        return Err(format!(
            "a saved, unanalyzed buffer must name the saved-content reason: {:?}",
            state.quarantine
        ));
    }
    Ok(())
}

#[test]
fn quarantine_transitions_fold_into_one_net_edge() {
    use QuarantineTransition::{Entered, Exited, ReasonChanged, Unchanged};
    let exited = Exited {
        was_disclosed: true,
    };
    assert_eq!(Entered.then(Unchanged), Entered);
    assert_eq!(Entered.then(ReasonChanged), Entered);
    assert_eq!(Unchanged.then(Entered), Entered);
    assert_eq!(Unchanged.then(Unchanged), Unchanged);
    assert_eq!(Unchanged.then(ReasonChanged), ReasonChanged);
    assert_eq!(ReasonChanged.then(Unchanged), ReasonChanged);
    assert_eq!(Entered.then(exited), Unchanged);
    assert_eq!(Unchanged.then(exited), exited);
    assert_eq!(exited.then(Unchanged), exited);
    assert_eq!(exited.then(ReasonChanged), Entered);
}

#[test]
fn quarantine_follows_buffer_against_analyzed_saved_content() -> Result<(), String> {
    let uri = test_uri("file:///workspace/src/lib.rs")?;
    let mut state = clean_document_state(&uri, "fn saved() {}");
    if state.refresh_quarantine() != QuarantineTransition::Unchanged {
        return Err("clean buffer must not enter quarantine".to_string());
    }
    state.text = "fn dirty() {}".to_string();
    if state.refresh_quarantine() != QuarantineTransition::Entered {
        return Err("diverging buffer must enter quarantine".to_string());
    }
    let Some(quarantine) = state.quarantine.as_mut() else {
        return Err("expected quarantine marker".to_string());
    };
    if quarantine.reason != DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent {
        return Err("wrong staleness reason for a diverging buffer".to_string());
    }
    quarantine.withdrawal_disclosed = true;
    // Further edits keep one episode and its disclosed marker.
    state.text = "fn dirtier() {}".to_string();
    if state.refresh_quarantine() != QuarantineTransition::Unchanged {
        return Err("still-dirty buffer must stay in the same episode".to_string());
    }
    if !state
        .quarantine
        .as_ref()
        .is_some_and(|quarantine| quarantine.withdrawal_disclosed)
    {
        return Err("disclosed marker must survive within an episode".to_string());
    }
    // Returning to the analyzed saved content lifts the quarantine.
    state.text = "fn saved() {}".to_string();
    if state.refresh_quarantine()
        != (QuarantineTransition::Exited {
            was_disclosed: true,
        })
    {
        return Err("matching buffer must lift the quarantine".to_string());
    }
    if state.is_quarantined() {
        return Err("quarantine marker must be cleared on lift".to_string());
    }
    Ok(())
}

#[test]
fn quarantine_without_analyzed_saved_content_names_missing_baseline() -> Result<(), String> {
    let uri = test_uri("file:///workspace/src/lib.rs")?;
    let mut state = clean_document_state(&uri, "fn saved() {}");
    state.analyzed_saved_digest = None;
    if state.refresh_quarantine() != QuarantineTransition::Entered {
        return Err("a missing analyzed baseline must quarantine".to_string());
    }
    let Some(quarantine) = &state.quarantine else {
        return Err("expected quarantine marker".to_string());
    };
    if quarantine.reason != DocumentStalenessReason::NoAnalyzedSavedContent {
        return Err("expected the no_analyzed_saved_content reason".to_string());
    }
    Ok(())
}

#[test]
fn adopting_the_committed_digest_lifts_never_analyzed_quarantine_only_for_matching_bytes()
-> Result<(), String> {
    let uri = test_uri("file:///workspace/src/lib.rs")?;
    let mut store = DocumentStore::default();
    let mut state = clean_document_state(&uri, "fn saved() {}");
    state.analyzed_saved_digest = None;
    state.analyzed_input_identity = None;
    state.refresh_quarantine();
    store.documents.insert(uri.clone(), state);

    let other = digest_of("fn other() {}");
    if store.adopt_committed_identity(&uri, &other, Some("input:42".to_string())) {
        return Err("a digest the saved bytes do not carry must not be adopted".to_string());
    }
    let quarantined = store
        .state_for_uri(&uri)
        .is_some_and(DocumentState::is_quarantined);
    if !quarantined {
        return Err("a refused adoption must leave the quarantine".to_string());
    }

    // A buffer that diverges from the saved bytes the snapshot analyzed
    // stays quarantined even when the saved digest matches.
    if let Some(mut state) = store.documents.get_mut(&uri) {
        state.text = "fn edited() {}".to_string();
    }
    let saved = digest_of("fn saved() {}");
    if store.adopt_committed_identity(&uri, &saved, Some("input:42".to_string())) {
        return Err("a diverging buffer must not adopt the committed digest".to_string());
    }
    if let Some(mut state) = store.documents.get_mut(&uri) {
        state.text = "fn saved() {}".to_string();
    }
    if !store.adopt_committed_identity(&uri, &saved, Some("input:42".to_string())) {
        return Err("matching saved bytes must adopt the committed digest".to_string());
    }
    let Some(state) = store.state_for_uri(&uri) else {
        return Err("expected the document state".to_string());
    };
    if state.is_quarantined() || state.analyzed_input_identity.as_deref() != Some("input:42") {
        return Err("adoption must clear quarantine and record the input identity".to_string());
    }
    Ok(())
}

/// #18070: an unchanged Python or TypeScript file opened after the first
/// analysis adopts its persisted saved bytes as its analyzed basis (the
/// basis a refresh records for an open non-Rust document), so it is not
/// paused as never analyzed. A diverging buffer, an unreadable saved
/// identity, unknown buffer authority, a Rust path, and a file written after
/// the analysis started still keep the quarantine.
#[test]
fn non_rust_clean_open_adopts_persisted_saved_bytes_only() -> Result<(), String> {
    let stamp = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "ripr-state-non-rust-adopt-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir failed: {err}"))?;
    let result = non_rust_clean_open_cases(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn non_rust_clean_open_cases(dir: &Path) -> Result<(), String> {
    let never_analyzed = |name: &str, text: &str| -> Result<(Uri, DocumentState), String> {
        let path = dir.join(name);
        std::fs::write(&path, text).map_err(|err| format!("write {name} failed: {err}"))?;
        let uri = crate::lsp::uri::file_uri_for_path(&path)
            .map_err(|err| format!("file URI failed: {err}"))?;
        let mut state = clean_document_state(&uri, text);
        state.path = path;
        state.analyzed_saved_digest = None;
        state.analyzed_input_identity = None;
        if state.refresh_quarantine() != QuarantineTransition::Entered {
            return Err(format!("{name} must start quarantined as never analyzed"));
        }
        Ok((uri, state))
    };
    let is_quarantined = |store: &DocumentStore, uri: &Uri| {
        store
            .state_for_uri(uri)
            .is_some_and(DocumentState::is_quarantined)
    };
    // Files written just now predate an analysis that starts well after them,
    // and postdate one that started well before them.
    let later_start = SystemTime::now() + Duration::from_secs(60);
    let earlier_start = SystemTime::now() - Duration::from_secs(60);

    let mut store = DocumentStore::default();
    let (fresh, state) = never_analyzed("fresh.py", "def fresh(): pass\n")?;
    store.documents.insert(fresh.clone(), state);
    if store.adopt_persisted_non_rust_identity(&fresh, None, earlier_start)
        || !is_quarantined(&store, &fresh)
    {
        return Err("a file written after the analysis started must stay quarantined".to_string());
    }

    let (python, state) = never_analyzed("test_utils.py", "def test(): pass\n")?;
    store.documents.insert(python.clone(), state);
    if !store.adopt_persisted_non_rust_identity(&python, Some("input:7".to_string()), later_start) {
        return Err("a clean Python open must adopt its persisted bytes".to_string());
    }
    let Some(state) = store.state_for_uri(&python) else {
        return Err("expected the Python document state".to_string());
    };
    if state.is_quarantined()
        || state.analyzed_saved_digest.as_deref() != Some(digest_of("def test(): pass\n").as_str())
        || state.analyzed_input_identity.as_deref() != Some("input:7")
    {
        return Err("adoption must clear quarantine and record the saved basis".to_string());
    }

    let (typescript, mut state) = never_analyzed("util.ts", "export const a = 1;\n")?;
    state.text = "export const a = 2;\n".to_string();
    store.documents.insert(typescript.clone(), state);
    if store.adopt_persisted_non_rust_identity(&typescript, None, later_start)
        || !is_quarantined(&store, &typescript)
    {
        return Err("a buffer that differs from the saved bytes must stay quarantined".to_string());
    }

    let (unreadable, mut state) = never_analyzed("gone.ts", "x\n")?;
    state.saved_digest = None;
    store.documents.insert(unreadable.clone(), state);
    if store.adopt_persisted_non_rust_identity(&unreadable, None, later_start)
        || !is_quarantined(&store, &unreadable)
    {
        return Err("an unreadable saved identity must stay quarantined".to_string());
    }

    let (unknown, mut state) = never_analyzed("unknown.ts", "y\n")?;
    state.buffer_authority_unknown = true;
    store.documents.insert(unknown.clone(), state);
    if store.adopt_persisted_non_rust_identity(&unknown, None, later_start)
        || !is_quarantined(&store, &unknown)
    {
        return Err("unknown buffer authority must stay quarantined".to_string());
    }

    let (rust, state) = never_analyzed("lib.rs", "fn saved() {}")?;
    store.documents.insert(rust.clone(), state);
    if store.adopt_persisted_non_rust_identity(&rust, None, later_start)
        || !is_quarantined(&store, &rust)
    {
        return Err("a Rust path keeps the producer-captured digest route".to_string());
    }
    Ok(())
}

#[test]
fn save_lifts_quarantine_when_buffer_matches_analyzed_saved_content() -> Result<(), String> {
    let uri = test_uri("file:///workspace/src/lib.rs")?;
    let mut store = DocumentStore::default();
    store
        .documents
        .insert(uri.clone(), clean_document_state(&uri, "fn saved() {}"));
    let transition = store.save(
        &uri,
        Some(digest_of("fn dirty() {}")),
        Some("fn dirty() {}".to_string()),
    );
    if transition != QuarantineTransition::Entered {
        return Err("saving divergent text must enter quarantine".to_string());
    }
    // Dedup-style save: the recorded saved digest is unchanged and the
    // buffer again matches the analyzed saved content, so the quarantine
    // lifts even though no refresh will run.
    let transition = store.save(
        &uri,
        Some(digest_of("fn saved() {}")),
        Some("fn saved() {}".to_string()),
    );
    if transition
        != (QuarantineTransition::Exited {
            was_disclosed: false,
        })
    {
        return Err("a buffer matching the analyzed saved content must lift".to_string());
    }
    Ok(())
}

#[test]
fn note_refresh_analyzed_records_identities_and_edges() -> Result<(), String> {
    let clean_uri = test_uri("file:///workspace/src/clean.rs")?;
    let dirty_uri = test_uri("file:///workspace/src/dirty.rs")?;
    let lifted_uri = test_uri("file:///workspace/src/lifted.rs")?;
    let mut store = DocumentStore::default();
    let mut clean = clean_document_state(&clean_uri, "fn clean() {}");
    clean.analyzed_saved_digest = None;
    let mut dirty = clean_document_state(&dirty_uri, "fn saved() {}");
    dirty.text = "fn dirty() {}".to_string();
    let mut lifted = clean_document_state(&lifted_uri, "fn saved() {}");
    lifted.quarantine = Some(DocumentQuarantine {
        reason: DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent,
        withdrawal_disclosed: true,
        episode: Arc::new(()),
    });
    store.documents.insert(clean_uri.clone(), clean);
    store.documents.insert(dirty_uri.clone(), dirty);
    store.documents.insert(lifted_uri.clone(), lifted);

    let analyzed = store
        .documents
        .iter()
        .map(|(uri, state)| (uri.clone(), state.saved_digest.clone()))
        .collect::<BTreeMap<_, _>>();
    let edges = store.note_refresh_analyzed(Some("input:42".to_string()), &analyzed, &[]);
    if edges.entered != vec![dirty_uri.clone()] {
        return Err(format!(
            "expected only the dirty document to enter quarantine: {:?}",
            edges.entered
        ));
    }
    if edges.exited != vec![(lifted_uri.clone(), true)] {
        return Err(format!(
            "expected the lifted document to exit with its disclosed marker: {:?}",
            edges.exited
        ));
    }
    let Some(dirty_state) = store.state_for_uri(&dirty_uri) else {
        return Err("missing dirty document state".to_string());
    };
    if dirty_state.analyzed_saved_digest != dirty_state.saved_digest {
        return Err("analyzed identity must track the saved identity".to_string());
    }
    if dirty_state.analyzed_input_identity.as_deref() != Some("input:42") {
        return Err("analyzed input identity must be recorded".to_string());
    }
    if store
        .state_for_uri(&lifted_uri)
        .is_some_and(|state| state.is_quarantined())
    {
        return Err("lifted document must be clean".to_string());
    }
    Ok(())
}

#[test]
fn note_refresh_analyzed_marks_pre_disclosed_entries() -> Result<(), String> {
    let uri = test_uri("file:///workspace/src/dirty.rs")?;
    let mut store = DocumentStore::default();
    let mut state = clean_document_state(&uri, "fn saved() {}");
    state.analyzed_saved_digest = None;
    state.quarantine = None;
    state.text = "fn dirty() {}".to_string();
    let analyzed_digest = state.saved_digest.clone();
    store.documents.insert(uri.clone(), state);
    let analyzed = BTreeMap::from([(uri.clone(), analyzed_digest)]);

    // The pending withdrawal was disclosed during publication, so the
    // episode created at commit must not disclose a second time.
    let edges = store.note_refresh_analyzed(None, &analyzed, std::slice::from_ref(&uri));
    if edges.entered != vec![uri.clone()] {
        return Err(format!(
            "expected the document to enter quarantine: {:?}",
            edges.entered
        ));
    }
    let Some(state) = store.state_for_uri(&uri) else {
        return Err("missing document state".to_string());
    };
    if !state
        .quarantine
        .as_ref()
        .is_some_and(|quarantine| quarantine.withdrawal_disclosed)
    {
        return Err("pre-disclosed episode must keep the disclosed marker".to_string());
    }
    Ok(())
}

#[test]
fn open_seeds_saved_identity_from_persisted_bytes() -> Result<(), String> {
    let stamp = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "ripr-state-open-seed-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir failed: {err}"))?;
    let path = dir.join("lib.rs");
    std::fs::write(&path, "fn on_disk() {}").map_err(|err| format!("write failed: {err}"))?;
    let uri = crate::lsp::uri::file_uri_for_path(&path)
        .map_err(|err| format!("file URI failed: {err}"))?;
    let mut store = DocumentStore::default();
    let transition = store.open(DidOpenTextDocumentParams {
        text_document: tower_lsp_server::ls_types::TextDocumentItem::new(
            uri.clone(),
            "rust".to_string(),
            1,
            "fn unsaved_buffer() {}".to_string(),
        ),
    });
    let result = (|| {
        if transition != QuarantineTransition::Entered {
            return Err("a divergent fresh buffer must enter quarantine".to_string());
        }
        let Some(state) = store.documents.get(&uri) else {
            return Err("missing opened document".to_string());
        };
        if state.saved_digest.as_deref() != Some(digest_of("fn on_disk() {}").as_str()) {
            return Err(
                "saved identity must come from persisted bytes, not the didOpen text".to_string(),
            );
        }
        if state.saved_digest.as_deref() == Some(digest_of("fn unsaved_buffer() {}").as_str()) {
            return Err("saved identity must not be seeded from the didOpen text".to_string());
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[test]
fn incremental_content_changes_apply_in_wire_order_for_utf16() -> Result<(), String> {
    let mut text = "a🎉b\r\nsecond\n".to_string();
    let changes = vec![
        TextDocumentContentChangeEvent {
            range: Some(tower_lsp_server::ls_types::Range {
                start: Position {
                    line: 0,
                    character: 1,
                },
                end: Position {
                    line: 0,
                    character: 3,
                },
            }),
            range_length: None,
            text: "é".to_string(),
        },
        TextDocumentContentChangeEvent {
            range: Some(tower_lsp_server::ls_types::Range {
                start: Position {
                    line: 1,
                    character: 0,
                },
                end: Position {
                    line: 1,
                    character: 6,
                },
            }),
            range_length: None,
            text: "next".to_string(),
        },
    ];
    apply_document_content_changes(&mut text, changes, &PositionEncodingKind::UTF16)
        .map_err(|()| "incremental UTF-16 change unexpectedly failed".to_string())?;
    if text != "aéb\r\nnext\n" {
        return Err(format!("unexpected incremental result: {text:?}"));
    }
    Ok(())
}

#[test]
fn incremental_positions_follow_the_negotiated_encoding() -> Result<(), String> {
    for (encoding, start, end) in [
        (PositionEncodingKind::UTF8, 1, 3),
        (PositionEncodingKind::UTF16, 1, 2),
        (PositionEncodingKind::UTF32, 1, 2),
    ] {
        let mut text = "aéb".to_string();
        apply_document_content_changes(
            &mut text,
            vec![TextDocumentContentChangeEvent {
                range: Some(tower_lsp_server::ls_types::Range {
                    start: Position {
                        line: 0,
                        character: start,
                    },
                    end: Position {
                        line: 0,
                        character: end,
                    },
                }),
                range_length: None,
                text: "X".to_string(),
            }],
            &encoding,
        )
        .map_err(|()| format!("change failed for encoding {encoding:?}"))?;
        if text != "aXb" {
            return Err(format!("wrong result for encoding {encoding:?}: {text:?}"));
        }
    }
    Ok(())
}

#[test]
fn incremental_positions_follow_lf_crlf_and_bare_cr_line_terminators() -> Result<(), String> {
    let edit = |text: &str, line: u32, character: u32| -> Result<String, String> {
        let mut buffer = text.to_string();
        let position = Position { line, character };
        apply_document_content_changes(
            &mut buffer,
            vec![TextDocumentContentChangeEvent {
                range: Some(tower_lsp_server::ls_types::Range {
                    start: position,
                    end: position,
                }),
                range_length: None,
                text: "X".to_string(),
            }],
            &PositionEncodingKind::UTF16,
        )
        .map_err(|()| format!("edit at {line}:{character} of {text:?} was refused"))?;
        Ok(buffer)
    };
    // CRLF control: the CR stays outside the span, line 1 starts after LF.
    assert_eq!(edit("ab\r\ncd", 0, 2)?, "abX\r\ncd");
    assert_eq!(edit("ab\r\ncd", 1, 0)?, "ab\r\nXcd");
    // A bare CR ends a line, mid-buffer and at the end of the buffer.
    assert_eq!(edit("ab\rcd", 1, 1)?, "ab\rcXd");
    assert_eq!(edit("ab\r", 1, 0)?, "ab\rX");
    assert_eq!(edit("ab\r", 0, 2)?, "abX\r");
    // An offset past the line end clamps to the line end (LSP 3.17).
    assert_eq!(edit("ab\r", 0, 3)?, "abX\r");
    // A line past the final line defaults back to the document end.
    assert_eq!(edit("ab\r", 2, 0)?, "ab\rX");
    // An empty final line after CRLF, and mixed terminators in one buffer.
    assert_eq!(edit("ab\r\n", 1, 0)?, "ab\r\nX");
    assert_eq!(edit("a\nb\rc\r\nd", 3, 1)?, "a\nb\rc\r\ndX");
    assert_eq!(edit("a\nb\rc\r\nd", 2, 0)?, "a\nb\rXc\r\nd");
    Ok(())
}

#[test]
fn incremental_change_rejects_mid_character_and_reversed_ranges() {
    let mut mid_surrogate = "a🎉b".to_string();
    let original = mid_surrogate.clone();
    let result = apply_document_content_changes(
        &mut mid_surrogate,
        vec![TextDocumentContentChangeEvent {
            range: Some(tower_lsp_server::ls_types::Range {
                start: Position {
                    line: 0,
                    character: 2,
                },
                end: Position {
                    line: 0,
                    character: 3,
                },
            }),
            range_length: None,
            text: "X".to_string(),
        }],
        &PositionEncodingKind::UTF16,
    );
    assert!(result.is_err());
    assert_eq!(mid_surrogate, original);

    let mut reversed = "abcd".to_string();
    let result = apply_document_content_changes(
        &mut reversed,
        vec![TextDocumentContentChangeEvent {
            range: Some(tower_lsp_server::ls_types::Range {
                start: Position {
                    line: 0,
                    character: 3,
                },
                end: Position {
                    line: 0,
                    character: 1,
                },
            }),
            range_length: None,
            text: "X".to_string(),
        }],
        &PositionEncodingKind::UTF16,
    );
    assert!(result.is_err());
    assert_eq!(reversed, "abcd");
}

fn ranged_insert(line: u32, character: u32, text: &str) -> TextDocumentContentChangeEvent {
    let at = Position { line, character };
    TextDocumentContentChangeEvent {
        range: Some(tower_lsp_server::ls_types::Range { start: at, end: at }),
        range_length: None,
        text: text.to_string(),
    }
}

fn tiny_limits() -> ContentChangeLimits {
    ContentChangeLimits {
        max_changes: 3,
        max_document_bytes: 16,
        max_scan_bytes: 40,
    }
}

#[test]
fn content_change_count_is_capped_and_refusal_leaves_the_buffer_untouched() {
    let encoding = PositionEncodingKind::UTF16;
    let within = vec![
        ranged_insert(0, 0, "a"),
        ranged_insert(0, 0, "b"),
        ranged_insert(0, 0, "c"),
    ];
    let mut text = "xy".to_string();
    assert!(
        apply_document_content_changes_within(&mut text, within, &encoding, tiny_limits()).is_ok()
    );
    assert_eq!(text, "cbaxy");

    let over = vec![
        ranged_insert(0, 0, "a"),
        ranged_insert(0, 0, "b"),
        ranged_insert(0, 0, "c"),
        ranged_insert(0, 0, "d"),
    ];
    let mut text = "xy".to_string();
    assert!(
        apply_document_content_changes_within(&mut text, over, &encoding, tiny_limits()).is_err()
    );
    assert_eq!(text, "xy");
}

#[test]
fn retained_document_size_is_capped_for_replacement_and_growth() {
    let encoding = PositionEncodingKind::UTF16;
    let replace = |len: usize| TextDocumentContentChangeEvent {
        range: None,
        range_length: None,
        text: "a".repeat(len),
    };
    let mut text = String::new();
    assert!(
        apply_document_content_changes_within(
            &mut text,
            vec![replace(16)],
            &encoding,
            tiny_limits()
        )
        .is_ok()
    );
    assert_eq!(text.len(), 16);
    assert!(
        apply_document_content_changes_within(
            &mut text,
            vec![replace(17)],
            &encoding,
            tiny_limits()
        )
        .is_err()
    );
    assert_eq!(text.len(), 16);
    // Growth by a ranged insert past the cap is refused; shrinking is not.
    let limits = ContentChangeLimits {
        max_scan_bytes: 1_000,
        ..tiny_limits()
    };
    assert!(
        apply_document_content_changes_within(
            &mut text,
            vec![ranged_insert(0, 0, "b")],
            &encoding,
            limits
        )
        .is_err()
    );
    assert_eq!(text, "a".repeat(16));
    let shrink = TextDocumentContentChangeEvent {
        range: Some(tower_lsp_server::ls_types::Range {
            start: Position {
                line: 0,
                character: 0,
            },
            end: Position {
                line: 0,
                character: 8,
            },
        }),
        range_length: None,
        text: "b".to_string(),
    };
    assert!(
        apply_document_content_changes_within(&mut text, vec![shrink], &encoding, limits).is_ok()
    );
    assert_eq!(text, format!("b{}", "a".repeat(8)));
}

#[test]
fn ranged_scan_work_is_budgeted_per_notification() {
    let encoding = PositionEncodingKind::UTF16;
    // Each ranged change on a 10-byte buffer is charged 20 scan bytes, so
    // a 40-byte budget admits two and refuses a third.
    let mut text = "0123456789".to_string();
    let two = vec![ranged_insert(0, 0, ""), ranged_insert(0, 0, "")];
    assert!(
        apply_document_content_changes_within(&mut text, two, &encoding, tiny_limits()).is_ok()
    );
    let three = vec![
        ranged_insert(0, 0, ""),
        ranged_insert(0, 0, ""),
        ranged_insert(0, 0, ""),
    ];
    assert!(
        apply_document_content_changes_within(&mut text, three, &encoding, tiny_limits()).is_err()
    );
    // Range-less replacements scan nothing, so they never spend budget.
    let replacements = (0..3)
        .map(|_| TextDocumentContentChangeEvent {
            range: None,
            range_length: None,
            text: "0123456789".to_string(),
        })
        .collect();
    assert!(
        apply_document_content_changes_within(&mut text, replacements, &encoding, tiny_limits())
            .is_ok()
    );
}

#[test]
fn production_limits_admit_an_ordinary_edit_and_refuse_the_stall_shape() {
    let encoding = PositionEncodingKind::UTF16;
    let mut text = "fn main() {}\n".repeat(1_000);
    assert!(
        apply_document_content_changes(&mut text, vec![ranged_insert(3, 0, "// x\n")], &encoding)
            .is_ok()
    );
    // The reported shape: a large newline-free buffer and a flood of
    // single-byte edits. It is refused before any scan.
    let mut big = "a".repeat(16 * 1024 * 1024);
    let flood: Vec<_> = (0..190_000).map(|_| ranged_insert(0, 0, "b")).collect();
    let started = std::time::Instant::now();
    assert!(apply_document_content_changes(&mut big, flood, &encoding).is_err());
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    assert_eq!(big.len(), 16 * 1024 * 1024);
    // Within the count cap the scan budget still stops a flood: a 16 MiB
    // buffer is charged 32 MiB per edit, so 8 fit and a 9th does not.
    let few: Vec<_> = (0..8).map(|_| ranged_insert(0, 0, "")).collect();
    assert!(apply_document_content_changes(&mut big, few, &encoding).is_ok());
    let many: Vec<_> = (0..9).map(|_| ranged_insert(0, 0, "")).collect();
    assert!(apply_document_content_changes(&mut big, many, &encoding).is_err());
}

/// Run explicitly to compare the real store admission path on the same
/// host. Virtual URIs isolate budget work from filesystem and refresh work.
#[test]
#[ignore = "manual document admission throughput measurement"]
fn document_budget_admission_measurement() -> Result<(), String> {
    for count in [4_000, 8_000, 20_000] {
        let mut store = DocumentStore::default();
        let started = std::time::Instant::now();
        for index in 0..count {
            let uri = test_uri(&format!("untitled:budget-{index}"))?;
            store.open(open_params(uri, "fn sample() {}"));
        }
        let elapsed = started.elapsed();
        assert_eq!(store.documents.len(), count);
        assert_eq!(
            store
                .documents
                .values()
                .filter(|state| !DocumentStore::is_store_overflow_placeholder(state))
                .count(),
            count.min(DOCUMENT_STORE_LIMITS.max_open_documents)
        );
        eprintln!(
            "document_budget_admission documents={count} wall_ms={}",
            elapsed.as_millis()
        );
    }
    Ok(())
}

/// The oracle intentionally recomputes from retained states, independent
/// of incremental totals and the overflow helper used by production.
fn assert_document_budget_matches_scan(store: &DocumentStore, absent: &Uri) {
    for uri in store.documents.keys().chain(std::iter::once(absent)) {
        let mut bytes = 0;
        let mut count = 0;
        for (stored, state) in &store.documents {
            if stored != uri {
                bytes += state.text.len();
                count += usize::from(!state.buffer_authority_unknown || !state.text.is_empty());
            }
        }
        assert_eq!(
            store.retained_bytes_except(uri),
            bytes,
            "bytes excluding {uri:?}"
        );
        assert_eq!(
            store.accepted_document_count_except(uri),
            count,
            "slots excluding {uri:?}"
        );
    }
}

#[test]
fn document_budget_matches_scan_across_mutation_and_recovery() -> Result<(), String> {
    let mut store = DocumentStore::with_limits(DocumentStoreLimits {
        max_open_documents: 4,
        max_retained_document_bytes: 128,
        max_overflow_placeholders: 64,
    });
    let absent = test_uri("untitled:absent")?;
    // Deterministic varied interleavings exercise caps, placeholders, reopen,
    // close, accepted empty buffers, failed edits and both recovery paths.
    let mut seed = 13_u64;
    for step in 0..2_000 {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let uri = test_uri(&format!("untitled:budget-{}", (seed >> 32) % 12))?;
        let text = "x".repeat(((seed >> 40) % 65) as usize);
        match (seed >> 48) % 7 {
            0 => {
                store.open(open_params(uri, &text));
            }
            1 => {
                store.close(close_params(uri));
            }
            2 => {
                store.change(
                    full_replace_params(uri, step, &text),
                    &PositionEncodingKind::UTF16,
                );
            }
            3 => {
                store.save(&uri, Some(digest_of(&text)), Some(text));
            }
            4 => {
                store.save(&uri, None, None);
            }
            5 => {
                store.invalidate_change(&uri, step);
            }
            _ => {
                // A valid replacement may change bytes before a subsequent
                // invalid range fails. Accounting must cover this return too.
                // A UTF-16 position inside the inserted surrogate pair is
                // refused whatever the text; a line past the end is not.
                let mut params = full_replace_params(uri, step, &text);
                params
                    .content_changes
                    .push(ranged_insert(0, 0, "\u{1F389}"));
                params.content_changes.push(ranged_insert(0, 1, "bad"));
                store.change(params, &PositionEncodingKind::UTF16);
            }
        }
        assert_document_budget_matches_scan(&store, &absent);
    }
    Ok(())
}

#[test]
fn document_budget_alias_invalidation_releases_an_empty_slot() -> Result<(), String> {
    let uri = test_uri("file:///workspace/src/empty.rs")?;
    let alias = test_uri("file://localhost/workspace/src/empty.rs")?;
    let other = test_uri("untitled:other")?;
    let absent = test_uri("untitled:absent")?;
    let mut store = DocumentStore::with_limits(DocumentStoreLimits {
        max_open_documents: 1,
        max_retained_document_bytes: 16,
        max_overflow_placeholders: 64,
    });
    store.open(open_params(uri.clone(), ""));
    store.open(open_params(other.clone(), "x"));
    assert_overflow_quarantined(&store, &other)?;
    // Exact URI differs; state_for_uri_mut must account for its alias hit.
    store.invalidate_change(&alias, 2);
    assert_document_budget_matches_scan(&store, &absent);
    store.change(
        full_replace_params(other.clone(), 3, "x"),
        &PositionEncodingKind::UTF16,
    );
    assert_accepted_text(&store, &other, "x")?;
    store.close(close_params(uri));
    store.close(close_params(other));
    assert_document_budget_matches_scan(&store, &absent);
    Ok(())
}

fn tiny_count_limits() -> DocumentStoreLimits {
    DocumentStoreLimits {
        max_open_documents: 2,
        max_retained_document_bytes: 1_024,
        max_overflow_placeholders: 64,
    }
}

fn tiny_byte_limits() -> DocumentStoreLimits {
    DocumentStoreLimits {
        max_open_documents: 8,
        max_retained_document_bytes: 16,
        max_overflow_placeholders: 64,
    }
}

fn open_params(uri: Uri, text: &str) -> DidOpenTextDocumentParams {
    DidOpenTextDocumentParams {
        text_document: tower_lsp_server::ls_types::TextDocumentItem::new(
            uri,
            "rust".to_string(),
            1,
            text.to_string(),
        ),
    }
}

fn close_params(uri: Uri) -> DidCloseTextDocumentParams {
    DidCloseTextDocumentParams {
        text_document: tower_lsp_server::ls_types::TextDocumentIdentifier::new(uri),
    }
}

fn full_replace_params(uri: Uri, version: i32, text: &str) -> DidChangeTextDocumentParams {
    DidChangeTextDocumentParams {
        text_document: tower_lsp_server::ls_types::VersionedTextDocumentIdentifier { uri, version },
        content_changes: vec![TextDocumentContentChangeEvent {
            range: None,
            range_length: None,
            text: text.to_string(),
        }],
    }
}

fn assert_overflow_quarantined(store: &DocumentStore, uri: &Uri) -> Result<(), String> {
    let Some(state) = store.state_for_uri(uri) else {
        return Err(format!("overflow URI must stay in the store: {uri:?}"));
    };
    if !state.text.is_empty() {
        return Err(format!(
            "overflow document must retain empty text, got {:?}",
            state.text
        ));
    }
    if !state.buffer_authority_unknown {
        return Err("overflow document must pin buffer_authority_unknown".to_string());
    }
    if state
        .quarantine
        .as_ref()
        .map(|quarantine| quarantine.reason)
        != Some(DocumentStalenessReason::DocumentStoreLimitReached)
    {
        return Err("overflow document must use the document-store-limit quarantine".into());
    }
    Ok(())
}

fn assert_accepted_text(store: &DocumentStore, uri: &Uri, text: &str) -> Result<(), String> {
    let Some(state) = store.state_for_uri(uri) else {
        return Err(format!("accepted URI must stay in the store: {uri:?}"));
    };
    if state.text != text {
        return Err(format!(
            "accepted document must retain its text, got {:?}",
            state.text
        ));
    }
    if state.buffer_authority_unknown {
        return Err("accepted document must not pin buffer_authority_unknown".to_string());
    }
    if state.store_limit_refused
        || state
            .quarantine
            .as_ref()
            .is_some_and(|quarantine| quarantine.reason.is_buffer_authority_loss())
    {
        return Err("accepted document must not use an authority-loss quarantine".into());
    }
    Ok(())
}

fn reason_of(store: &DocumentStore, uri: &Uri) -> Option<DocumentStalenessReason> {
    store.state_for_uri(uri).and_then(|state| {
        state
            .quarantine
            .as_ref()
            .map(|quarantine| quarantine.reason)
    })
}

fn reversed_range_change(uri: Uri, version: i32) -> DidChangeTextDocumentParams {
    let mut params = full_replace_params(uri, version, "x");
    params.content_changes[0].range = Some(tower_lsp_server::ls_types::Range {
        start: Position {
            line: 0,
            character: 5,
        },
        end: Position {
            line: 0,
            character: 1,
        },
    });
    params
}

#[test]
fn store_limit_flag_clears_on_recovery_so_a_later_bad_edit_is_an_edit_failure() -> Result<(), String>
{
    let first = test_uri("file:///workspace/src/a.rs")?;
    let second = test_uri("file:///workspace/src/b.rs")?;
    let overflow = test_uri("file:///workspace/src/c.rs")?;
    let encoding = PositionEncodingKind::UTF16;
    let mut store = DocumentStore::with_limits(tiny_count_limits());
    store.open(open_params(first, "fn a() {}"));
    store.open(open_params(second.clone(), "fn b() {}"));
    store.open(open_params(overflow.clone(), "fn overflow() {}"));
    if reason_of(&store, &overflow) != Some(DocumentStalenessReason::DocumentStoreLimitReached) {
        return Err("overflow placeholder must name the store limit".to_string());
    }
    store.close(close_params(second));
    store.change(
        full_replace_params(overflow.clone(), 2, "fn recovered() {}"),
        &encoding,
    );
    assert_accepted_text(&store, &overflow, "fn recovered() {}")?;
    store.change(reversed_range_change(overflow.clone(), 3), &encoding);
    if reason_of(&store, &overflow) != Some(DocumentStalenessReason::InvalidIncrementalChange) {
        return Err("a failed edit after recovery must report the edit failure".to_string());
    }
    Ok(())
}

#[test]
fn existing_document_refused_at_the_byte_cap_names_the_store_limit() -> Result<(), String> {
    let uri = test_uri("file:///workspace/src/a.rs")?;
    let encoding = PositionEncodingKind::UTF16;
    let mut store = DocumentStore::with_limits(tiny_byte_limits());
    store.open(open_params(uri.clone(), "aaaaaaaa"));
    assert_accepted_text(&store, &uri, "aaaaaaaa")?;
    store.change(
        full_replace_params(uri.clone(), 2, "bbbbbbbbbbbbbbbbbbbbbbbb"),
        &encoding,
    );
    if reason_of(&store, &uri) != Some(DocumentStalenessReason::DocumentStoreLimitReached) {
        return Err("replacement past the retained-text cap must name the store limit".into());
    }
    // A genuinely bad edit under the same tight headroom stays an edit failure.
    let other = test_uri("file:///workspace/src/b.rs")?;
    store.open(open_params(other.clone(), "cc"));
    store.change(reversed_range_change(other.clone(), 2), &encoding);
    if reason_of(&store, &other) != Some(DocumentStalenessReason::InvalidIncrementalChange) {
        return Err("a rejected range must not be blamed on the store cap".into());
    }
    Ok(())
}

#[test]
fn invalidating_an_overflow_placeholder_keeps_the_store_limit_reason() -> Result<(), String> {
    let first = test_uri("file:///workspace/src/a.rs")?;
    let second = test_uri("file:///workspace/src/b.rs")?;
    let overflow = test_uri("file:///workspace/src/c.rs")?;
    let mut store = DocumentStore::with_limits(tiny_count_limits());
    store.open(open_params(first, "fn a() {}"));
    store.open(open_params(second, "fn b() {}"));
    store.open(open_params(overflow.clone(), "fn overflow() {}"));
    store.invalidate_change(&overflow, 2);
    assert_overflow_quarantined(&store, &overflow)?;
    if DocumentStalenessReason::DocumentStoreLimitReached.as_str() != "document_store_limit_reached"
    {
        return Err("store-limit reason id must stay stable".to_string());
    }
    Ok(())
}

#[test]
fn open_document_count_cap_quarantines_the_overflow_uri() -> Result<(), String> {
    let first = test_uri("file:///workspace/src/a.rs")?;
    let second = test_uri("file:///workspace/src/b.rs")?;
    let overflow = test_uri("file:///workspace/src/c.rs")?;
    let mut store = DocumentStore::with_limits(tiny_count_limits());
    store.open(open_params(first.clone(), "fn a() {}"));
    store.open(open_params(second.clone(), "fn b() {}"));
    store.open(open_params(overflow.clone(), "fn overflow() {}"));
    assert_accepted_text(&store, &first, "fn a() {}")?;
    assert_accepted_text(&store, &second, "fn b() {}")?;
    assert_overflow_quarantined(&store, &overflow)?;
    Ok(())
}

#[test]
fn closing_a_document_frees_the_open_count_budget() -> Result<(), String> {
    let first = test_uri("file:///workspace/src/a.rs")?;
    let second = test_uri("file:///workspace/src/b.rs")?;
    let third = test_uri("file:///workspace/src/c.rs")?;
    let mut store = DocumentStore::with_limits(tiny_count_limits());
    store.open(open_params(first.clone(), "fn a() {}"));
    store.open(open_params(second.clone(), "fn b() {}"));
    store.open(open_params(third.clone(), "fn c() {}"));
    assert_overflow_quarantined(&store, &third)?;
    store.close(close_params(second.clone()));
    store.close(close_params(third.clone()));
    store.open(open_params(third.clone(), "fn c() {}"));
    assert_accepted_text(&store, &first, "fn a() {}")?;
    assert_accepted_text(&store, &third, "fn c() {}")?;
    if store.documents.contains_key(&second) {
        return Err("closed document must leave the store".to_string());
    }
    Ok(())
}

#[test]
fn full_replacement_of_a_count_overflow_uri_stays_quarantined() -> Result<(), String> {
    let first = test_uri("file:///workspace/src/a.rs")?;
    let second = test_uri("file:///workspace/src/b.rs")?;
    let overflow = test_uri("file:///workspace/src/c.rs")?;
    let mut store = DocumentStore::with_limits(tiny_count_limits());
    store.open(open_params(first.clone(), "fn a() {}"));
    store.open(open_params(second.clone(), "fn b() {}"));
    store.open(open_params(overflow.clone(), "fn overflow() {}"));
    assert_overflow_quarantined(&store, &overflow)?;
    let over_cap = store.change(
        full_replace_params(overflow.clone(), 2, "fn still_over() {}"),
        &PositionEncodingKind::UTF16,
    );
    if over_cap != QuarantineTransition::Unchanged {
        return Err("count-overflow full replacement must not restore authority".to_string());
    }
    assert_overflow_quarantined(&store, &overflow)?;
    store.close(close_params(second));
    let recovered = store.change(
        full_replace_params(overflow.clone(), 3, "fn recovered() {}"),
        &PositionEncodingKind::UTF16,
    );
    if recovered == QuarantineTransition::Unchanged
        && store
            .state_for_uri(&overflow)
            .is_some_and(|state| state.buffer_authority_unknown)
    {
        return Err("closing an accepted document must free a slot for overflow recovery".into());
    }
    assert_accepted_text(&store, &overflow, "fn recovered() {}")?;
    Ok(())
}

#[test]
fn reopening_an_existing_uri_at_the_count_cap_is_accepted() -> Result<(), String> {
    let first = test_uri("file:///workspace/src/a.rs")?;
    let second = test_uri("file:///workspace/src/b.rs")?;
    let mut store = DocumentStore::with_limits(tiny_count_limits());
    store.open(open_params(first.clone(), "fn a() {}"));
    store.open(open_params(second.clone(), "fn b() {}"));
    store.open(open_params(first.clone(), "fn a_reopened() {}"));
    assert_accepted_text(&store, &first, "fn a_reopened() {}")?;
    assert_accepted_text(&store, &second, "fn b() {}")?;
    if store.documents.len() != 2 {
        return Err("reopen must replace the existing URI, not add a third".to_string());
    }
    let overflow = test_uri("file:///workspace/src/c.rs")?;
    store.open(open_params(overflow.clone(), "fn overflow() {}"));
    store.open(open_params(overflow.clone(), "fn overflow_reopen() {}"));
    assert_overflow_quarantined(&store, &overflow)?;
    Ok(())
}

#[test]
fn open_total_retained_bytes_are_capped_and_reopen_counts_the_delta() -> Result<(), String> {
    let first = test_uri("file:///workspace/src/a.rs")?;
    let second = test_uri("file:///workspace/src/b.rs")?;
    let overflow = test_uri("file:///workspace/src/c.rs")?;
    let mut store = DocumentStore::with_limits(tiny_byte_limits());
    store.open(open_params(first.clone(), "aaaaaaaa"));
    store.open(open_params(second.clone(), "bbbbbbbb"));
    assert_accepted_text(&store, &first, "aaaaaaaa")?;
    assert_accepted_text(&store, &second, "bbbbbbbb")?;
    store.open(open_params(overflow.clone(), "c"));
    assert_overflow_quarantined(&store, &overflow)?;
    // Replacing first in place must count the delta (8 -> 8), not
    // 8 + 8 + 8, or the reopen would be falsely refused.
    store.open(open_params(first.clone(), "aaaaaaaa"));
    assert_accepted_text(&store, &first, "aaaaaaaa")?;
    Ok(())
}

#[test]
fn full_replacement_over_the_store_byte_cap_stays_quarantined() -> Result<(), String> {
    let first = test_uri("file:///workspace/src/a.rs")?;
    let overflow = test_uri("file:///workspace/src/b.rs")?;
    let mut store = DocumentStore::with_limits(tiny_byte_limits());
    store.open(open_params(first.clone(), "aaaaaaaa"));
    store.open(open_params(overflow.clone(), "bbbbbbbbb"));
    assert_overflow_quarantined(&store, &overflow)?;
    let transition = store.change(
        full_replace_params(overflow.clone(), 2, "bbbbbbbbb"),
        &PositionEncodingKind::UTF16,
    );
    if transition != QuarantineTransition::Unchanged {
        return Err("over-cap full replacement must not lift overflow quarantine".to_string());
    }
    assert_overflow_quarantined(&store, &overflow)?;
    Ok(())
}

#[test]
fn under_cap_open_retains_text_and_does_not_pin_invalid_change() -> Result<(), String> {
    let uri = test_uri("file:///workspace/src/lib.rs")?;
    let mut store = DocumentStore::default();
    store.open(open_params(uri.clone(), "fn main() {}"));
    assert_accepted_text(&store, &uri, "fn main() {}")?;
    Ok(())
}

#[test]
fn incremental_change_list_is_transactional_on_late_rejection() {
    let mut text = "abcd".to_string();
    let result = apply_document_content_changes(
        &mut text,
        vec![
            TextDocumentContentChangeEvent {
                range: Some(tower_lsp_server::ls_types::Range {
                    start: Position {
                        line: 0,
                        character: 0,
                    },
                    end: Position {
                        line: 0,
                        character: 1,
                    },
                }),
                range_length: None,
                text: "A".to_string(),
            },
            TextDocumentContentChangeEvent {
                // A reversed range: rejected after the first change applied.
                range: Some(tower_lsp_server::ls_types::Range {
                    start: Position {
                        line: 0,
                        character: 3,
                    },
                    end: Position {
                        line: 0,
                        character: 1,
                    },
                }),
                range_length: None,
                text: "X".to_string(),
            },
        ],
        &PositionEncodingKind::UTF16,
    );
    assert!(result.is_err());
    assert_eq!(text, "abcd");
}

#[test]
fn invalid_incremental_change_enters_fail_closed_quarantine() -> Result<(), String> {
    let uri = test_uri("file:///workspace/src/lib.rs")?;
    let mut store = DocumentStore::default();
    store
        .documents
        .insert(uri.clone(), clean_document_state(&uri, "a🎉b"));
    let transition = store.change(
        DidChangeTextDocumentParams {
            text_document: tower_lsp_server::ls_types::VersionedTextDocumentIdentifier {
                uri: uri.clone(),
                version: 2,
            },
            content_changes: vec![TextDocumentContentChangeEvent {
                range: Some(tower_lsp_server::ls_types::Range {
                    start: Position {
                        line: 0,
                        character: 2,
                    },
                    end: Position {
                        line: 0,
                        character: 3,
                    },
                }),
                range_length: None,
                text: "X".to_string(),
            }],
        },
        &PositionEncodingKind::UTF16,
    );
    if transition != QuarantineTransition::Entered {
        return Err("an invalid incremental change must enter quarantine".to_string());
    }
    let Some(state) = store.state_for_uri(&uri) else {
        return Err("missing document state".to_string());
    };
    if state.quarantine.as_ref().map(|q| q.reason)
        != Some(DocumentStalenessReason::InvalidIncrementalChange)
    {
        return Err("invalid incremental change must name its quarantine reason".to_string());
    }
    if state.text != "a🎉b" {
        return Err("a rejected incremental change must not corrupt retained text".to_string());
    }
    Ok(())
}

#[test]
fn unavailable_position_encoding_invalidates_without_mutating_retained_text() -> Result<(), String>
{
    let uri = test_uri("file:///workspace/src/lib.rs")?;
    let mut store = DocumentStore::default();
    store
        .documents
        .insert(uri.clone(), clean_document_state(&uri, "aéb"));

    let transition = store.invalidate_change(&uri, 2);
    if transition != QuarantineTransition::Entered {
        return Err("uninterpretable didChange must enter quarantine".to_string());
    }
    let Some(state) = store.state_for_uri(&uri) else {
        return Err("missing document state".to_string());
    };
    if state.version != Some(2) {
        return Err("uninterpretable didChange must still advance the observed version".into());
    }
    if state.text != "aéb" {
        return Err("uninterpretable didChange must not guess an encoding or mutate text".into());
    }
    if state.quarantine.as_ref().map(|q| q.reason)
        != Some(DocumentStalenessReason::InvalidIncrementalChange)
    {
        return Err("uninterpretable didChange must use invalid-change quarantine".into());
    }
    Ok(())
}

#[test]
fn invalid_incremental_state_requires_full_replacement_to_recover() -> Result<(), String> {
    let uri = test_uri("file:///workspace/src/lib.rs")?;
    let mut store = DocumentStore::default();
    let mut state = clean_document_state(&uri, "abcd");
    state.quarantine = Some(DocumentQuarantine {
        reason: DocumentStalenessReason::InvalidIncrementalChange,
        withdrawal_disclosed: true,
        episode: Arc::new(()),
    });
    store.documents.insert(uri.clone(), state);

    let range_only = store.change(
        DidChangeTextDocumentParams {
            text_document: tower_lsp_server::ls_types::VersionedTextDocumentIdentifier {
                uri: uri.clone(),
                version: 3,
            },
            content_changes: vec![TextDocumentContentChangeEvent {
                range: Some(tower_lsp_server::ls_types::Range {
                    start: Position {
                        line: 0,
                        character: 0,
                    },
                    end: Position {
                        line: 0,
                        character: 1,
                    },
                }),
                range_length: None,
                text: "X".to_string(),
            }],
        },
        &PositionEncodingKind::UTF16,
    );
    if range_only != QuarantineTransition::Unchanged {
        return Err("range-only edit must not recover unknown buffer authority".to_string());
    }
    let Some(state) = store.state_for_uri(&uri) else {
        return Err("missing document state".to_string());
    };
    if state.text != "abcd"
        || state.quarantine.as_ref().map(|q| q.reason)
            != Some(DocumentStalenessReason::InvalidIncrementalChange)
    {
        return Err("range-only edit must preserve invalid-change quarantine".to_string());
    }

    let recovered = store.change(
        DidChangeTextDocumentParams {
            text_document: tower_lsp_server::ls_types::VersionedTextDocumentIdentifier {
                uri: uri.clone(),
                version: 4,
            },
            content_changes: vec![
                TextDocumentContentChangeEvent {
                    range: None,
                    range_length: None,
                    text: "wxyz".to_string(),
                },
                TextDocumentContentChangeEvent {
                    range: Some(tower_lsp_server::ls_types::Range {
                        start: Position {
                            line: 0,
                            character: 0,
                        },
                        end: Position {
                            line: 0,
                            character: 1,
                        },
                    }),
                    range_length: None,
                    text: "W".to_string(),
                },
            ],
        },
        &PositionEncodingKind::UTF16,
    );
    if recovered != QuarantineTransition::ReasonChanged {
        // The document remains quarantined because the recovered buffer
        // still differs from the analyzed saved digest. What changes is
        // the reason: buffer authority is known again, so the episode
        // continues and only the marker text is replaced (#15316).
        return Err(format!(
            "recovery must continue the existing quarantine episode under a new reason: {recovered:?}"
        ));
    }
    let Some(state) = store.state_for_uri(&uri) else {
        return Err("missing recovered document state".to_string());
    };
    if state.text != "Wxyz" {
        return Err(format!(
            "full replacement did not recover buffer: {:?}",
            state.text
        ));
    }
    if state.quarantine.as_ref().map(|q| q.reason)
        != Some(DocumentStalenessReason::BufferDivergesFromAnalyzedSavedContent)
    {
        return Err("full replacement must restore ordinary dirty-buffer quarantine".to_string());
    }
    if !state
        .quarantine
        .as_ref()
        .is_some_and(|quarantine| quarantine.withdrawal_disclosed)
    {
        return Err("recovery inside one quarantine episode must retain disclosure state".into());
    }
    Ok(())
}

#[test]
fn save_without_client_text_during_unknown_buffer_authority_refuses_identity() -> Result<(), String>
{
    let uri = test_uri("file:///workspace/src/lib.rs")?;
    let mut store = DocumentStore::default();
    let mut state = clean_document_state(&uri, "fn saved() {}");
    state.quarantine = Some(DocumentQuarantine {
        reason: DocumentStalenessReason::InvalidIncrementalChange,
        withdrawal_disclosed: true,
        episode: Arc::new(()),
    });
    state.buffer_authority_unknown = true;
    store.documents.insert(uri.clone(), state);

    // includeText: false: the caller can only offer a digest of the same
    // disowned buffer. The store must adopt neither identity and must not
    // let the recomputation lift the fail-closed quarantine (#1746).
    let transition = store.save(&uri, Some(digest_of("fn fabricated() {}")), None);
    if transition != QuarantineTransition::Unchanged {
        return Err("an unobserved save must not move the quarantine edges".to_string());
    }
    let Some(state) = store.state_for_uri(&uri) else {
        return Err("missing document state".to_string());
    };
    if state.saved_digest.as_deref() != Some(digest_of("fn saved() {}").as_str()) {
        return Err("an unobserved save must not adopt a fabricated digest".to_string());
    }
    if state
        .quarantine
        .as_ref()
        .map(|quarantine| quarantine.reason)
        != Some(DocumentStalenessReason::InvalidIncrementalChange)
    {
        return Err("unknown buffer authority must hold the quarantine".to_string());
    }

    // Client-provided save text is itself the authoritative document
    // content: it restores ordinary staleness semantics.
    let transition = store.save(
        &uri,
        Some(digest_of("fn saved() {}")),
        Some("fn saved() {}".to_string()),
    );
    if transition
        != (QuarantineTransition::Exited {
            was_disclosed: true,
        })
    {
        return Err("client save text must restore authority and end the episode".to_string());
    }
    Ok(())
}

#[test]
fn refresh_commit_cannot_lift_unknown_buffer_authority_quarantine() -> Result<(), String> {
    let uri = test_uri("file:///workspace/src/lib.rs")?;
    let mut store = DocumentStore::default();
    let mut state = clean_document_state(&uri, "fn saved() {}");
    state.quarantine = Some(DocumentQuarantine {
        reason: DocumentStalenessReason::InvalidIncrementalChange,
        withdrawal_disclosed: true,
        episode: Arc::new(()),
    });
    state.buffer_authority_unknown = true;
    store.documents.insert(uri.clone(), state);

    // The committed snapshot analyzed exactly the frozen buffer's bytes;
    // the ordinary recomputation would read that as clean and lift the
    // quarantine even though no full replacement ever re-established
    // buffer authority (#1746).
    let analyzed = store
        .documents
        .iter()
        .map(|(uri, state)| (uri.clone(), state.saved_digest.clone()))
        .collect::<BTreeMap<_, _>>();
    let edges = store.note_refresh_analyzed(Some("input:43".to_string()), &analyzed, &[]);
    if !edges.entered.is_empty() || !edges.exited.is_empty() {
        return Err(format!(
            "unknown buffer authority must hold the quarantine across a refresh commit: {edges:?}"
        ));
    }
    let Some(state) = store.state_for_uri(&uri) else {
        return Err("missing document state".to_string());
    };
    if state
        .quarantine
        .as_ref()
        .map(|quarantine| quarantine.reason)
        != Some(DocumentStalenessReason::InvalidIncrementalChange)
    {
        return Err("refresh commit must keep the invalid-change quarantine".to_string());
    }
    Ok(())
}

#[test]
fn saved_digest_refuses_oversized_and_non_regular_paths() -> Result<(), String> {
    let stamp = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "ripr-state-saved-bound-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir failed: {err}"))?;
    let result = (|| {
        let limit = crate::lsp::transport_bounds::MAX_MESSAGE_BYTES as u64;
        let at_limit = dir.join("at_limit.rs");
        std::fs::File::create(&at_limit)
            .and_then(|file| file.set_len(limit))
            .map_err(|err| format!("create at-limit file failed: {err}"))?;
        let at_limit_uri = crate::lsp::uri::file_uri_for_path(&at_limit)
            .map_err(|err| format!("file URI failed: {err}"))?;
        if read_saved_digest(&at_limit_uri).is_none() {
            return Err("a file within the message bound must still be digested".to_string());
        }
        // Sparse: a client-named multi-GB file must not be read whole.
        let oversized = dir.join("oversized.rs");
        std::fs::File::create(&oversized)
            .and_then(|file| file.set_len(limit + 1))
            .map_err(|err| format!("create oversized file failed: {err}"))?;
        let oversized_uri = crate::lsp::uri::file_uri_for_path(&oversized)
            .map_err(|err| format!("file URI failed: {err}"))?;
        if read_saved_digest(&oversized_uri).is_some() {
            return Err("a file larger than one LSP message must not be read".to_string());
        }
        let directory_uri = crate::lsp::uri::file_uri_for_path(&dir)
            .map_err(|err| format!("file URI failed: {err}"))?;
        if read_saved_digest(&directory_uri).is_some() {
            return Err("a directory has no saved digest".to_string());
        }
        #[cfg(target_os = "linux")]
        if read_saved_bytes(Path::new("/dev/zero")).is_some() {
            return Err("a device must not be read as saved content".to_string());
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[test]
fn parent_directory_uri_does_not_seed_saved_digest_from_traversed_bytes() -> Result<(), String> {
    let stamp = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir =
        std::env::temp_dir().join(format!("ripr-state-dotdot-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(dir.join("a"))
        .map_err(|err| format!("create temp dir failed: {err}"))?;
    std::fs::write(dir.join("secret.txt"), "secret-bytes")
        .map_err(|err| format!("write secret failed: {err}"))?;
    let keep_path = dir.join("a").join("keep.txt");
    std::fs::write(&keep_path, "keep-bytes").map_err(|err| format!("write keep failed: {err}"))?;
    let keep_uri = crate::lsp::uri::file_uri_for_path(&keep_path)
        .map_err(|err| format!("keep URI failed: {err}"))?;
    // `%2e%2e` decodes to `..`. The `a` directory exists, so a decoder that
    // admits the segment lets `std::fs::read` resolve it to secret.txt.
    let display = dir.to_string_lossy().replace('\\', "/");
    let rooted = if display.starts_with('/') {
        display
    } else {
        format!("/{display}")
    };
    let traversal = format!("file://{rooted}/a/%2e%2e/secret.txt");
    let traversal_uri = test_uri(&traversal)?;
    let mut store = DocumentStore::default();
    store.open(DidOpenTextDocumentParams {
        text_document: tower_lsp_server::ls_types::TextDocumentItem::new(
            keep_uri.clone(),
            "rust".to_string(),
            1,
            "client-keep".to_string(),
        ),
    });
    store.open(DidOpenTextDocumentParams {
        text_document: tower_lsp_server::ls_types::TextDocumentItem::new(
            traversal_uri.clone(),
            "rust".to_string(),
            1,
            "client-secret".to_string(),
        ),
    });
    let result = (|| {
        let Some(keep) = store.documents.get(&keep_uri) else {
            return Err("missing admitted document".to_string());
        };
        if keep.saved_digest.as_deref() != Some(digest_of("keep-bytes").as_str()) {
            return Err(
                "an admitted sibling must still seed its digest from its own bytes".to_string(),
            );
        }
        if path_from_file_uri(&traversal_uri).is_some() {
            return Err("parent-segment URI must not be admitted as a local path".to_string());
        }
        let Some(state) = store.documents.get(&traversal_uri) else {
            return Err("missing traversal document".to_string());
        };
        if state.saved_digest.is_some() {
            return Err(format!(
                "refused parent-segment URI must not seed a saved digest: {:?}",
                state.saved_digest
            ));
        }
        let (pending, _) = store.pending_analyzed_digests(&PathBuf::new(), &Default::default());
        if matches!(pending.get(&traversal_uri), Some(Some(_))) {
            return Err(
                "pending analyzed digest must not read through a parent segment".to_string(),
            );
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// A refused `file:` URI is a relative path. On Unix, `file:/a/../../secret`
/// resolves to `<cwd>/secret` when `<cwd>/file:/a` exists. The digest reads
/// must not follow that fallback. The control read is the oracle: if it
/// cannot see the secret, this test is blind rather than green.
#[cfg(unix)]
#[test]
fn refused_parent_uri_is_not_read_from_a_file_scheme_cwd_directory() -> Result<(), String> {
    let cwd = std::env::current_dir().map_err(|err| format!("cwd failed: {err}"))?;
    let scheme_root = cwd.join("file:");
    let nested = scheme_root.join("a");
    let created_root = !scheme_root.exists();
    let created_nested = !nested.exists();
    let secret_name = format!("ripr-uri-cwd-secret-{}", std::process::id());
    let secret = cwd.join(&secret_name);
    let wire = format!("file:///a/../../{secret_name}");
    let prepared = (|| {
        std::fs::create_dir_all(&nested)
            .map_err(|err| format!("create file-scheme dir failed: {err}"))?;
        std::fs::write(&secret, "secret-bytes")
            .map_err(|err| format!("write secret failed: {err}"))?;
        Ok(())
    })();
    let result = prepared.and_then(|()| {
        let control = std::fs::read(PathBuf::from(&wire)).map_err(|err| {
            format!(
                "cwd fixture must resolve the refused wire string, or the oracle is blind: {err}"
            )
        })?;
        if control != b"secret-bytes" {
            return Err("cwd fixture resolved a different file".to_string());
        }
        let uri = test_uri(&wire)?;
        if path_from_file_uri(&uri).is_some() {
            return Err("parent-segment URI must stay refused".to_string());
        }
        let mut store = DocumentStore::default();
        store.open(DidOpenTextDocumentParams {
            text_document: tower_lsp_server::ls_types::TextDocumentItem::new(
                uri.clone(),
                "rust".to_string(),
                1,
                "client-text".to_string(),
            ),
        });
        let Some(state) = store.documents.get(&uri) else {
            return Err("missing document".to_string());
        };
        if state.saved_digest.is_some() {
            return Err(format!(
                "refused URI must not digest the cwd traversal target: {:?}",
                state.saved_digest
            ));
        }
        let (pending, _) = store.pending_analyzed_digests(&PathBuf::new(), &Default::default());
        if matches!(pending.get(&uri), Some(Some(_))) {
            return Err("pending digest must not read the cwd traversal target".to_string());
        }
        Ok(())
    });
    let _ = std::fs::remove_file(&secret);
    if created_nested {
        let _ = std::fs::remove_dir_all(&nested);
    }
    if created_root {
        let _ = std::fs::remove_dir(&scheme_root);
    }
    result
}

#[test]
fn rejected_uri_document_path_fallback_is_never_contained() -> Result<(), String> {
    // `document_path` keeps the wire string when the shared URI decoder
    // refuses the URI. That text is relative, so without the containment
    // guard it would join under any selected root and read as a workspace
    // file. #4060.
    let root = PathBuf::from("/workspace/ripr");
    for value in [
        "file://remote.example/workspace/ripr/src/lib.rs",
        "file://127.0.0.1/workspace/ripr/src/lib.rs",
        "file:////remote.example/share/workspace/ripr/src/lib.rs",
        "FILE://LOCALHOST/workspace/ripr/src/lib.rs?revision=1",
        "file:/workspace/ripr/src/lib.rs#symbol",
        "file:///a/../../etc/passwd",
        "file://localhost/tmp/%2e%2e/etc/passwd",
        "file:///workspace/src/../lib.rs",
    ] {
        let uri = test_uri(value)?;
        let fallback = document_path(&uri);
        if !fallback.is_relative() {
            return Err(format!("expected a relative fallback for {value}"));
        }
        if crate::lsp::uri::path_is_within_root(&root, &fallback) {
            return Err(format!(
                "rejected-URI fallback must not read as contained: {value}"
            ));
        }
        if crate::lsp::uri::file_uri_is_within_root(&root, &uri) {
            return Err(format!("rejected URI must not be contained: {value}"));
        }
    }

    // The admitted spelling still yields a real absolute path that does
    // resolve under the same root, so the guard is not over-broad.
    let admitted = document_path(&test_uri("file:///workspace/ripr/src/lib.rs")?);
    if admitted.as_path() != std::path::Path::new("/workspace/ripr/src/lib.rs") {
        return Err(format!(
            "admitted URI must keep its local path: {admitted:?}"
        ));
    }
    if !crate::lsp::uri::path_is_within_root(&root, &admitted) {
        return Err("an admitted local path must stay contained".to_string());
    }
    Ok(())
}

#[test]
fn analysis_health_run_status_preserves_limited_partial_scope() {
    // RIPR-PROP-0019 (#1999): a partial partition is a limited run
    // state; the DTO must not fall through to "full" (#2142 review).
    let health = AnalysisHealth {
        snapshot_id: Some("snap-1".to_string()),
        state: AnalysisAttemptState::Succeeded,
        snapshot_run_status: Some(crate::analysis::PartialDiffScope::RUN_STATUS.to_string()),
        ..AnalysisHealth::default()
    };
    assert_eq!(health.run_status(), "limited_partial_scope");
}

#[test]
fn snapshot_consistency_counts_gap_record_diagnostics() -> Result<(), String> {
    let uri = test_uri("file:///workspace/src/pricing.rs")?;
    let mut diagnostics_by_uri = BTreeMap::new();
    diagnostics_by_uri.insert(uri, vec![gap_diagnostic()]);
    let snapshot = AnalysisSnapshot {
        root: PathBuf::from("/workspace"),
        rust_consumed_sources: Default::default(),
        input_identity: None,
        analyzed_head: None,
        base: None,
        mode: Mode::Draft,
        refresh: RefreshMetadata::default(),
        findings: Vec::new(),
        analysis_outcome: None,
        diagnostic_profile: LspDiagnosticProfile::Full,
        classified_seams: Vec::new(),
        repair_card_candidate_seams: None,
        gap_artifacts: Vec::new(),
        gap_artifact_rejections: Vec::new(),
        harness_facts: HarnessFactsOnSnapshot::NotRegistered,
        diagnostics_by_uri: diagnostics_by_uri.into(),
        diagnostic_uri_index: None,
        delivery_selection: None,
        seams_deferred: false,
        seam_inventory_on_full_refresh: false,
        partial_scope: None,
        component_outcomes: Vec::new(),
        out_of_scope_test_file_findings: 0,
        owner_opt_out_findings: 0,
        unavailable_adapter: UnavailableAdapterCoverage::default(),
        untracked_routed_paths: Vec::new(),
        open_untracked_paths: Default::default(),
        language_view: None,
        rust_diagnostic_origins: Default::default(),
        start_here: None,
    };

    if !snapshot.is_consistent() {
        return Err("gap diagnostics should count as explicit diagnostics".to_string());
    }
    Ok(())
}

#[test]
fn snapshot_consistency_rejects_unknown_extra_diagnostic() -> Result<(), String> {
    let uri = test_uri("file:///workspace/src/pricing.rs")?;
    let mut diagnostics_by_uri = BTreeMap::new();
    diagnostics_by_uri.insert(uri, vec![plain_diagnostic()]);
    let snapshot = AnalysisSnapshot {
        root: PathBuf::from("/workspace"),
        rust_consumed_sources: Default::default(),
        input_identity: None,
        analyzed_head: None,
        base: None,
        mode: Mode::Draft,
        refresh: RefreshMetadata::default(),
        findings: Vec::new(),
        analysis_outcome: None,
        diagnostic_profile: LspDiagnosticProfile::Full,
        classified_seams: Vec::new(),
        repair_card_candidate_seams: None,
        gap_artifacts: Vec::new(),
        gap_artifact_rejections: Vec::new(),
        harness_facts: HarnessFactsOnSnapshot::NotRegistered,
        diagnostics_by_uri: diagnostics_by_uri.into(),
        diagnostic_uri_index: None,
        delivery_selection: None,
        seams_deferred: false,
        seam_inventory_on_full_refresh: false,
        partial_scope: None,
        component_outcomes: Vec::new(),
        out_of_scope_test_file_findings: 0,
        owner_opt_out_findings: 0,
        unavailable_adapter: UnavailableAdapterCoverage::default(),
        untracked_routed_paths: Vec::new(),
        open_untracked_paths: Default::default(),
        language_view: None,
        rust_diagnostic_origins: Default::default(),
        start_here: None,
    };

    if snapshot.is_consistent() {
        return Err("plain diagnostics should still require matching source evidence".to_string());
    }
    Ok(())
}

#[test]
fn snapshot_consistency_counts_scope_guard_disclosures() -> Result<(), String> {
    // #2299 / #4325: the oversized-diff warning is a governed,
    // code-marked limited-run disclosure, so it is accounted without
    // findings, seams, or gap records. A lookalike with a different code
    // stays unaccounted.
    let uri = test_uri("file:///workspace/src/pricing.rs")?;
    let mut scope_guard = plain_diagnostic();
    scope_guard.code = Some(tower_lsp_server::ls_types::NumberOrString::String(
        crate::lsp::diagnostic_catalog::DIFF_SCOPE_OVERSIZED_CODE.to_string(),
    ));
    let mut diagnostics_by_uri = BTreeMap::new();
    diagnostics_by_uri.insert(uri.clone(), vec![scope_guard]);
    let snapshot = AnalysisSnapshot {
        root: PathBuf::from("/workspace"),
        rust_consumed_sources: Default::default(),
        input_identity: None,
        analyzed_head: None,
        base: None,
        mode: Mode::Draft,
        refresh: RefreshMetadata::default(),
        findings: Vec::new(),
        analysis_outcome: None,
        diagnostic_profile: LspDiagnosticProfile::Full,
        classified_seams: Vec::new(),
        repair_card_candidate_seams: None,
        gap_artifacts: Vec::new(),
        gap_artifact_rejections: Vec::new(),
        harness_facts: HarnessFactsOnSnapshot::NotRegistered,
        diagnostics_by_uri: diagnostics_by_uri.into(),
        diagnostic_uri_index: None,
        delivery_selection: None,
        seams_deferred: false,
        seam_inventory_on_full_refresh: false,
        partial_scope: None,
        component_outcomes: Vec::new(),
        out_of_scope_test_file_findings: 0,
        owner_opt_out_findings: 0,
        unavailable_adapter: UnavailableAdapterCoverage::default(),
        untracked_routed_paths: Vec::new(),
        open_untracked_paths: Default::default(),
        language_view: None,
        rust_diagnostic_origins: Default::default(),
        start_here: None,
    };

    if !snapshot.is_consistent() {
        return Err("scope-guard disclosures should count as explicit diagnostics".to_string());
    }

    let mut lookalike = plain_diagnostic();
    lookalike.code = Some(tower_lsp_server::ls_types::NumberOrString::String(
        "ripr-something-else".to_string(),
    ));
    let mut lookalike_by_uri = BTreeMap::new();
    lookalike_by_uri.insert(uri, vec![lookalike]);
    let lookalike_snapshot = AnalysisSnapshot {
        diagnostics_by_uri: lookalike_by_uri.into(),
        ..snapshot
    };

    if lookalike_snapshot.is_consistent() {
        return Err("a lookalike code must stay unaccounted".to_string());
    }
    Ok(())
}

fn preview_withheld_snapshot(code: &str) -> Result<AnalysisSnapshot, String> {
    let uri = test_uri("file:///workspace/src/pricing.py")?;
    let mut marker = plain_diagnostic();
    marker.code = Some(tower_lsp_server::ls_types::NumberOrString::String(
        code.to_string(),
    ));
    let mut diagnostics_by_uri = BTreeMap::new();
    diagnostics_by_uri.insert(uri, vec![marker]);
    Ok(AnalysisSnapshot {
        root: PathBuf::from("/workspace"),
        rust_consumed_sources: Default::default(),
        input_identity: None,
        analyzed_head: None,
        base: None,
        mode: Mode::Draft,
        refresh: RefreshMetadata::default(),
        findings: Vec::new(),
        analysis_outcome: None,
        diagnostic_profile: LspDiagnosticProfile::Actionable,
        classified_seams: Vec::new(),
        repair_card_candidate_seams: None,
        gap_artifacts: Vec::new(),
        gap_artifact_rejections: Vec::new(),
        harness_facts: HarnessFactsOnSnapshot::NotRegistered,
        diagnostics_by_uri: diagnostics_by_uri.into(),
        diagnostic_uri_index: None,
        delivery_selection: None,
        seams_deferred: false,
        seam_inventory_on_full_refresh: false,
        partial_scope: None,
        component_outcomes: Vec::new(),
        out_of_scope_test_file_findings: 0,
        owner_opt_out_findings: 0,
        unavailable_adapter: UnavailableAdapterCoverage::default(),
        untracked_routed_paths: Vec::new(),
        open_untracked_paths: Default::default(),
        language_view: None,
        rust_diagnostic_origins: Default::default(),
        start_here: None,
    })
}

#[test]
fn snapshot_consistency_counts_preview_withheld_marker() -> Result<(), String> {
    // #11296: the governed marker is accounted without a finding.
    let snapshot = preview_withheld_snapshot(
        crate::lsp::diagnostic_catalog::DIAGNOSTIC_PREVIEW_WITHHELD_CODE,
    )?;
    if !snapshot.is_consistent() {
        return Err("the preview-withheld marker should be accounted".to_string());
    }
    Ok(())
}

#[test]
fn snapshot_consistency_rejects_preview_withheld_lookalike() -> Result<(), String> {
    let lookalike = preview_withheld_snapshot("ripr-diagnostic-preview-withheld-x")?;
    if lookalike.is_consistent() {
        return Err("a lookalike code must stay unaccounted".to_string());
    }
    Ok(())
}

fn gap_diagnostic() -> Diagnostic {
    let mut diagnostic = plain_diagnostic();
    diagnostic.data = Some(serde_json::json!({
        "source": "gap_decision_ledger",
        "gap_id": "gap:pr:pricing:threshold-boundary"
    }));
    diagnostic
}

fn plain_diagnostic() -> Diagnostic {
    Diagnostic {
        range: Range {
            start: Position {
                line: 10,
                character: 0,
            },
            end: Position {
                line: 10,
                character: 120,
            },
        },
        severity: None,
        code: None,
        code_description: None,
        source: Some("ripr".to_string()),
        message: "test diagnostic".to_string(),
        related_information: None,
        tags: None,
        data: None,
    }
}

fn test_uri(uri: &str) -> Result<Uri, String> {
    uri.parse::<Uri>()
        .map_err(|err| format!("failed to parse test URI: {err}"))
}

fn folder(uri: &str) -> Result<WorkspaceFolder, String> {
    Ok(WorkspaceFolder {
        uri: test_uri(uri)?,
        name: "test".to_string(),
    })
}

fn entry_paths(set: &WorkspaceFolderSet) -> Vec<PathBuf> {
    set.entries()
        .iter()
        .map(|entry| entry.path.clone())
        .collect()
}

#[test]
fn workspace_folder_set_canonicalizes_order_and_duplicates() -> Result<(), String> {
    let first = WorkspaceFolderSet::from_folder_list(&[
        folder("file:///workspace/b")?,
        folder("file:///workspace/a")?,
        folder("file:///workspace/b")?,
    ])
    .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
    let second = WorkspaceFolderSet::from_folder_list(&[
        folder("file:///workspace/a")?,
        folder("file:///workspace/b")?,
    ])
    .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
    if first != second {
        return Err("an equivalent folder list in any order must canonicalize equal".to_string());
    }
    if entry_paths(&first) != vec![PathBuf::from("/workspace/a"), PathBuf::from("/workspace/b")] {
        return Err("entries must sort by normalized path".to_string());
    }
    if first.selection() != WorkspaceFolderSelection::AmbiguousFolders {
        return Err("two folders must read as ambiguous".to_string());
    }
    let empty = WorkspaceFolderSet::default();
    if empty.selection() != WorkspaceFolderSelection::NoFolders {
        return Err("an empty set must read as no_folders".to_string());
    }
    Ok(())
}

#[test]
fn workspace_folder_set_rejects_invalid_file_uri() -> Result<(), String> {
    let rejection = WorkspaceFolderSet::from_folder_list(&[folder("https://example.test/x")?])
        .err()
        .ok_or_else(|| "a non-file URI must be rejected".to_string())?;
    if rejection.kind != WorkspaceFolderEventRejectionKind::InvalidFileUri {
        return Err("expected the invalid_file_uri rejection kind".to_string());
    }
    if rejection.kind.as_str() != "invalid_file_uri" {
        return Err("unexpected rejection kind string".to_string());
    }
    Ok(())
}

#[test]
fn workspace_folder_set_apply_event_validates_before_mutating() -> Result<(), String> {
    let mut set = WorkspaceFolderSet::from_folder_list(&[folder("file:///workspace/a")?])
        .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
    let epoch = set.folder_set_epoch();

    // Duplicate addition: already stored.
    let rejection = set
        .apply_event(&[folder("file:///workspace/a")?], &[])
        .err()
        .ok_or_else(|| "adding a stored folder must be rejected".to_string())?;
    if rejection.kind != WorkspaceFolderEventRejectionKind::DuplicateAddition {
        return Err("expected duplicate_addition for a stored folder".to_string());
    }
    // Duplicate addition within one event.
    let rejection = set
        .apply_event(
            &[
                folder("file:///workspace/b")?,
                folder("file:///workspace/b")?,
            ],
            &[],
        )
        .err()
        .ok_or_else(|| "adding the same folder twice must be rejected".to_string())?;
    if rejection.kind != WorkspaceFolderEventRejectionKind::DuplicateAddition {
        return Err("expected duplicate_addition within one event".to_string());
    }
    // Contradictory event.
    let rejection = set
        .apply_event(
            &[folder("file:///workspace/b")?],
            &[folder("file:///workspace/b")?],
        )
        .err()
        .ok_or_else(|| "add+remove of one folder must be rejected".to_string())?;
    if rejection.kind != WorkspaceFolderEventRejectionKind::ContradictoryEvent {
        return Err("expected contradictory_event".to_string());
    }
    // Removal of an unknown folder.
    let rejection = set
        .apply_event(&[], &[folder("file:///workspace/b")?])
        .err()
        .ok_or_else(|| "removing an unknown folder must be rejected".to_string())?;
    if rejection.kind != WorkspaceFolderEventRejectionKind::UnknownRemoval {
        return Err("expected unknown_removal".to_string());
    }
    // Every rejection left the set untouched: entries, epoch, and the
    // last applied event identity are unchanged.
    if set.entries().len() != 1
        || set.folder_set_epoch() != epoch
        || set.last_applied_event().is_some()
    {
        return Err("a rejected event must not mutate the stored set".to_string());
    }
    Ok(())
}

#[test]
fn workspace_folder_set_rejects_membership_capacity_at_exact_limit_plus_one() -> Result<(), String>
{
    let folders: Vec<WorkspaceFolder> = (0
        ..=super::super::workspace_folder_bounds::MAX_WORKSPACE_FOLDER_ENTRIES)
        .map(|index| folder(&format!("file:///workspace/f{index}")))
        .collect::<Result<Vec<_>, _>>()?;
    let rejection = WorkspaceFolderSet::from_folder_list(&folders)
        .err()
        .ok_or_else(|| "one over the entry limit must be rejected".to_string())?;
    if rejection.kind != WorkspaceFolderEventRejectionKind::MembershipCapacityExceeded {
        return Err("expected membership_capacity_exceeded".to_string());
    }
    if rejection.detail.contains("file:///") {
        return Err("rejection detail must not echo folder URIs".to_string());
    }
    Ok(())
}

#[test]
fn workspace_folder_set_apply_event_rejects_cumulative_growth() -> Result<(), String> {
    let limit = super::super::workspace_folder_bounds::MAX_WORKSPACE_FOLDER_ENTRIES;
    let mut set = WorkspaceFolderSet::default();
    for index in 0..limit {
        set.apply_event(&[folder(&format!("file:///workspace/f{index}"))?], &[])
            .map_err(|rejection| format!("unexpected rejection at {index}: {rejection:?}"))?;
    }
    if set.entries().len() != limit {
        return Err("exact limit must be retained".to_string());
    }
    let rejection = set
        .apply_event(&[folder("file:///workspace/extra")?], &[])
        .err()
        .ok_or_else(|| "cumulative growth past the cap must be rejected".to_string())?;
    if rejection.kind != WorkspaceFolderEventRejectionKind::MembershipCapacityExceeded {
        return Err("expected membership_capacity_exceeded".to_string());
    }
    if set.entries().len() != limit {
        return Err("a rejected event must not mutate membership".to_string());
    }
    Ok(())
}

#[test]
fn workspace_folder_set_removal_allows_addition_after_capacity_rejection() -> Result<(), String> {
    let limit = super::super::workspace_folder_bounds::MAX_WORKSPACE_FOLDER_ENTRIES;
    let mut set = WorkspaceFolderSet::default();
    for index in 0..limit {
        set.apply_event(&[folder(&format!("file:///workspace/f{index}"))?], &[])
            .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
    }
    set.apply_event(&[folder("file:///workspace/extra")?], &[])
        .err()
        .ok_or_else(|| "expected capacity rejection".to_string())?;
    set.apply_event(&[], &[folder("file:///workspace/f0")?])
        .map_err(|rejection| format!("removal must succeed: {rejection:?}"))?;
    set.apply_event(&[folder("file:///workspace/recovered")?], &[])
        .map_err(|rejection| format!("addition after removal must succeed: {rejection:?}"))?;
    Ok(())
}

#[test]
fn workspace_folder_set_rejects_oversized_single_uri() -> Result<(), String> {
    let long =
        "a".repeat(super::super::workspace_folder_bounds::MAX_WORKSPACE_FOLDER_URI_BYTES + 1);
    let rejection =
        WorkspaceFolderSet::from_folder_list(&[folder(&format!("file:///workspace/{long}"))?])
            .err()
            .ok_or_else(|| "oversized URI must be rejected".to_string())?;
    if rejection.kind != WorkspaceFolderEventRejectionKind::MembershipCapacityExceeded {
        return Err("expected membership_capacity_exceeded for oversized URI".to_string());
    }
    Ok(())
}

#[test]
fn workspace_folder_set_apply_event_tracks_epoch_and_event_identity() -> Result<(), String> {
    let mut set = WorkspaceFolderSet::default();
    // First folder after none: one content change, one applied event.
    let outcome = set
        .apply_event(&[folder("file:///workspace/a")?], &[])
        .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
    if !outcome.changed || outcome.folder_set_epoch != 1 || outcome.event_id != 1 {
        return Err("the first addition must change the set exactly once".to_string());
    }
    if set.selection() != WorkspaceFolderSelection::SingleFolder
        || set.last_applied_event() != Some(1)
    {
        return Err("one stored folder must select as single_folder".to_string());
    }
    // An empty delta is accepted but changes nothing and bumps no epoch.
    let outcome = set
        .apply_event(&[], &[])
        .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
    if outcome.changed || outcome.folder_set_epoch != 1 || outcome.event_id != 2 {
        return Err("an empty delta must be a recorded no-op".to_string());
    }
    if set.last_applied_event() != Some(2) {
        return Err("an accepted no-op event still advances the event identity".to_string());
    }
    // A direct switch in one event replaces the entries canonically.
    let outcome = set
        .apply_event(
            &[folder("file:///workspace/b")?],
            &[folder("file:///workspace/a")?],
        )
        .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
    if !outcome.changed
        || outcome.folder_set_epoch != 2
        || entry_paths(&set) != vec![PathBuf::from("/workspace/b")]
    {
        return Err("a one-event switch must replace the stored entries".to_string());
    }
    // A full-list reconciliation with an equivalent set is a no-op.
    let replaced = set
        .replace_from_folder_list(&[folder("file:///workspace/b")?])
        .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
    if replaced || set.folder_set_epoch() != 2 {
        return Err("an equivalent reconciliation must not bump the epoch".to_string());
    }
    // A different reconciliation list replaces and bumps.
    let replaced = set
        .replace_from_folder_list(&[
            folder("file:///workspace/c")?,
            folder("file:///workspace/b")?,
        ])
        .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
    if !replaced
        || set.folder_set_epoch() != 3
        || entry_paths(&set) != vec![PathBuf::from("/workspace/b"), PathBuf::from("/workspace/c")]
    {
        return Err("a changed reconciliation must replace canonically".to_string());
    }
    Ok(())
}

#[test]
fn workspace_folder_set_reconciliation_with_equivalent_uri_spelling_is_noop() -> Result<(), String>
{
    // Identity is the normalized path, not the URI spelling
    // (RIPR-SPEC-0139): a reconciliation answer that re-sends the same
    // folder with a byte-different but path-equivalent URI spelling
    // (here: percent-encoded characters) is a no-op — no epoch bump, no
    // entry change, and the stored spelling is kept for display.
    let mut set = WorkspaceFolderSet::from_folder_list(&[folder("file:///workspace/ab")?])
        .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
    if set
        .apply_event(&[folder("file:///workspace/cd")?], &[])
        .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?
        .folder_set_epoch
        != 1
    {
        return Err("setup: the addition must bump the epoch once".to_string());
    }
    let replaced = set
        .replace_from_folder_list(&[
            folder("file:///workspace/%61%62")?,
            folder("file:///workspace/%63d")?,
        ])
        .map_err(|rejection| format!("unexpected rejection: {rejection:?}"))?;
    if replaced || set.folder_set_epoch() != 1 {
        return Err("a path-equivalent respelling must not bump the epoch".to_string());
    }
    if entry_paths(&set)
        != vec![
            PathBuf::from("/workspace/ab"),
            PathBuf::from("/workspace/cd"),
        ]
    {
        return Err("a path-equivalent respelling must not change entries".to_string());
    }
    if set.entries().iter().any(|entry| entry.uri.contains('%')) {
        return Err("the stored URI spelling must be kept, not rewritten".to_string());
    }
    // The consistency check agrees: both spellings match the stored set.
    if !set.matches_folder_list_paths(&[
        folder("file:///workspace/%61%62")?,
        folder("file:///workspace/cd")?,
    ]) {
        return Err("path-equivalent spellings must be consistent".to_string());
    }
    if set.matches_folder_list_paths(&[folder("file:///workspace/ab")?]) {
        return Err("a smaller list must not be consistent".to_string());
    }
    if set.matches_folder_list_paths(&[folder("https://example.test/ab")?]) {
        return Err("an unparseable list must not be consistent".to_string());
    }
    Ok(())
}

/// The view of a run whose python adapter was not selected, beside a
/// complete rust sibling. Built from the aggregate, as the producer does.
fn python_unavailable_outcome() -> Result<LanguageCompletenessView, String> {
    use crate::analysis::language_outcome::{LanguageAggregate, LanguageAnalysisOutcomeV1};
    let mut aggregate = LanguageAggregate::new("full".to_string());
    aggregate.record(LanguageAnalysisOutcomeV1::not_selected(
        "python",
        1,
        "language not in the effective [languages].enabled set",
        "full",
    ));
    Ok(LanguageCompletenessView::from_aggregate(
        &aggregate.finish(),
    ))
}

#[test]
fn unavailable_adapter_named_path_requires_matching_aggregate_row() -> Result<(), String> {
    let coverage = UnavailableAdapterCoverage {
        named_paths: vec!["zpy/pricing.py".to_string()],
        incomplete_languages: Vec::new(),
        ..Default::default()
    };
    let relative = Path::new("zpy/pricing.py");
    if coverage.not_enabled_language(relative, None).is_some() {
        return Err(
            "named paths without a matching aggregate row must not invent not_analyzed".into(),
        );
    }
    let outcome = python_unavailable_outcome()?;
    if coverage.not_enabled_language(relative, Some(&outcome)) != Some(LanguageId::Python) {
        return Err("a named changed python file must bind to python".into());
    }
    if coverage
        .not_enabled_language(Path::new("src/main.rs"), Some(&outcome))
        .is_some()
    {
        return Err("a rust sibling must not inherit the python limitation".into());
    }
    if coverage
        .not_enabled_language(Path::new("zpy/unchanged.py"), Some(&outcome))
        .is_some()
    {
        return Err("an unnamed python file must stay outside a complete listing".into());
    }
    Ok(())
}

#[test]
fn unavailable_adapter_named_path_matches_producer_literal_percent() -> Result<(), String> {
    let coverage =
        UnavailableAdapterCoverage::from_preview_advisories(&[PreviewLanguageAdvisory {
            language: "python".to_string(),
            file_count: 1,
            sample_paths: vec!["zpy/pricing_%.py".to_string()],
            changed_paths: Vec::new(),
            javascript_file_count: 0,
            enabled: false,
            nested_packages: Vec::new(),
        }]);
    let outcome = python_unavailable_outcome()?;
    if coverage.not_enabled_language(Path::new("zpy/pricing_%.py"), Some(&outcome))
        != Some(LanguageId::Python)
    {
        return Err(
            "a producer-raw % in the sample path must still bind the opened document".into(),
        );
    }
    if coverage
        .not_enabled_language(Path::new("zpy/pricing_%25.py"), Some(&outcome))
        .is_some()
    {
        return Err("a distinct %25 filename must not match a literal-% sample".into());
    }
    Ok(())
}

#[test]
fn unavailable_adapter_incomplete_listing_fail_closes_by_language() -> Result<(), String> {
    let coverage = UnavailableAdapterCoverage {
        named_paths: vec!["zpy/a.py".to_string()],
        incomplete_languages: vec!["python".to_string()],
        ..Default::default()
    };
    let outcome = python_unavailable_outcome()?;
    if coverage.not_enabled_language(Path::new("zpy/b.py"), Some(&outcome))
        != Some(LanguageId::Python)
    {
        return Err("an incomplete listing must fail closed for other python files".into());
    }
    if coverage
        .not_enabled_language(Path::new("web/discount.ts"), Some(&outcome))
        .is_some()
    {
        return Err("an incomplete python listing must not cover typescript".into());
    }
    Ok(())
}

#[test]
fn unavailable_adapter_nested_python_disclosure_uses_session_root() -> Result<(), String> {
    let coverage =
        UnavailableAdapterCoverage::from_preview_advisories(&[PreviewLanguageAdvisory {
            language: "python".to_string(),
            file_count: 1,
            sample_paths: vec!["libs/b/x.py".to_string()],
            changed_paths: Vec::new(),
            javascript_file_count: 0,
            enabled: false,
            nested_packages: vec!["libs/a".to_string(), "libs/b".to_string()],
        }]);
    // Absolute on the host: `/work/mono` has no drive on Windows, so it
    // would be resolved against the working directory.
    let session_root = if cfg!(windows) {
        concat!("C", ":/work/mono")
    } else {
        "/work/mono"
    };
    let disclosure = coverage
        .nested_python_disclosure(Path::new(session_root))
        .ok_or_else(|| "expected nested python disclosure".to_string())?;
    let expected = format!("{session_root}/libs/b");
    assert_eq!(
        disclosure.suggested_check_root.as_deref(),
        Some(expected.as_str())
    );
    assert!(disclosure.lsp_notice_suffix().contains("libs/b"));
    Ok(())
}

#[test]
fn unavailable_adapter_from_preview_advisories_skips_enabled_runs() {
    let coverage = UnavailableAdapterCoverage::from_preview_advisories(&[
        PreviewLanguageAdvisory {
            language: "python".to_string(),
            file_count: 1,
            sample_paths: vec!["zpy/pricing.py".to_string()],
            changed_paths: Vec::new(),
            javascript_file_count: 0,
            enabled: false,
            nested_packages: Vec::new(),
        },
        PreviewLanguageAdvisory {
            language: "typescript".to_string(),
            file_count: 1,
            sample_paths: vec!["web/discount.ts".to_string()],
            changed_paths: Vec::new(),
            javascript_file_count: 0,
            enabled: true,
            nested_packages: Vec::new(),
        },
    ]);
    assert_eq!(coverage.named_paths, vec!["zpy/pricing.py".to_string()]);
    assert!(coverage.incomplete_languages.is_empty());
    let incomplete =
        UnavailableAdapterCoverage::from_preview_advisories(&[PreviewLanguageAdvisory {
            language: "python".to_string(),
            file_count: 4,
            sample_paths: vec!["a.py".to_string(), "b.py".to_string(), "c.py".to_string()],
            changed_paths: Vec::new(),
            javascript_file_count: 0,
            enabled: false,
            nested_packages: Vec::new(),
        }]);
    assert_eq!(incomplete.incomplete_languages, vec!["python".to_string()]);
}

#[test]
fn unavailable_adapter_paths_eq_impl_matches_mixed_case_only_when_asked() -> Result<(), String> {
    let git = normalize_unavailable_adapter_path(Path::new("zpy/pricing.py"));
    let editor = normalize_unavailable_adapter_path(Path::new("ZPY/Pricing.py"));
    if git == editor {
        return Err("the mixed-case fixture must actually differ before matching".into());
    }
    if !unavailable_adapter_paths_eq_impl(&git, &editor, true) {
        return Err(
            "Windows named-path identity must treat Git casing and editor URI casing as the same file"
                .into(),
        );
    }
    if unavailable_adapter_paths_eq_impl(&git, &editor, false) {
        return Err("Linux named-path identity must stay case-sensitive".into());
    }
    if !unavailable_adapter_paths_eq_impl(&git, &git, false)
        || !unavailable_adapter_paths_eq_impl(&git, &git, true)
    {
        return Err("an exact sample must match in both modes".into());
    }
    let other = normalize_unavailable_adapter_path(Path::new("zpy/helpers.py"));
    if unavailable_adapter_paths_eq_impl(&git, &other, true) {
        return Err("a distinct filename must not match even when ignoring ascii case".into());
    }
    Ok(())
}

#[test]
fn unavailable_adapter_named_path_mixed_case_follows_host_file_identity() -> Result<(), String> {
    let coverage = UnavailableAdapterCoverage {
        named_paths: vec!["zpy/pricing.py".to_string()],
        incomplete_languages: Vec::new(),
        ..Default::default()
    };
    let outcome = python_unavailable_outcome()?;
    let mixed = coverage.not_enabled_language(Path::new("ZPY/Pricing.py"), Some(&outcome));
    let expected = crate::output::path::host_paths_case_insensitive().then_some(LanguageId::Python);
    if mixed != expected {
        return Err(format!(
            "named-path mixed-case identity must follow host file identity, got {mixed:?}"
        ));
    }
    Ok(())
}

#[test]
fn unavailable_adapter_paths_eq_impl_keeps_percent_and_case_distinct() -> Result<(), String> {
    let literal = normalize_unavailable_adapter_path(Path::new("zpy/pricing_%.py"));
    let encoded = normalize_unavailable_adapter_path(Path::new("zpy/pricing_%25.py"));
    if unavailable_adapter_paths_eq_impl(&literal, &encoded, true)
        || unavailable_adapter_paths_eq_impl(&literal, &encoded, false)
    {
        return Err("a literal % sample must not bind a distinct %25 filename".into());
    }
    let mixed_literal = normalize_unavailable_adapter_path(Path::new("ZPY/Pricing_%.py"));
    if !unavailable_adapter_paths_eq_impl(&literal, &mixed_literal, true) {
        return Err("Windows must still bind mixed-case names that contain a literal %".into());
    }
    Ok(())
}

#[test]
fn route_unavailable_adapter_document_folds_extension_only_when_asked() -> Result<(), String> {
    let exact = Path::new("zpy/pricing.py");
    if route_unavailable_adapter_document_impl(exact, false) != Some(LanguageId::Python)
        || route_unavailable_adapter_document_impl(exact, true) != Some(LanguageId::Python)
    {
        return Err("an exact lowercase extension must route in both modes".into());
    }
    let upper = Path::new("ZPY/Pricing.PY");
    if crate::analysis::route(upper).is_some() {
        return Err("the shared router must stay case-sensitive so this gap is real".into());
    }
    if route_unavailable_adapter_document_impl(upper, false).is_some() {
        return Err("Linux must not route an uppercase extension".into());
    }
    if route_unavailable_adapter_document_impl(upper, true) != Some(LanguageId::Python) {
        return Err("Windows must route an uppercase extension after ASCII fold".into());
    }
    if route_unavailable_adapter_document_impl(Path::new("notes.TXT"), true).is_some() {
        return Err("folding must not invent a language for an unrelated extension".into());
    }
    Ok(())
}

#[test]
fn unavailable_adapter_named_path_uppercase_extension_follows_host() -> Result<(), String> {
    let coverage = UnavailableAdapterCoverage {
        named_paths: vec!["zpy/pricing.py".to_string()],
        incomplete_languages: Vec::new(),
        ..Default::default()
    };
    let outcome = python_unavailable_outcome()?;
    let mixed = coverage.not_enabled_language(Path::new("ZPY/Pricing.PY"), Some(&outcome));
    let expected = crate::output::path::host_paths_case_insensitive().then_some(LanguageId::Python);
    if mixed != expected {
        return Err(format!(
            "uppercase-extension identity must follow host file identity, got {mixed:?}"
        ));
    }
    Ok(())
}

#[test]
fn unavailable_adapter_language_follows_the_aggregate_row_not_limitation_text() -> Result<(), String>
{
    use crate::analysis::LanguageRunStatus;
    use crate::analysis::language_outcome::{LanguageAggregate, LanguageAnalysisOutcomeV1};
    let view_of = |children: Vec<LanguageAnalysisOutcomeV1>| {
        let mut aggregate = LanguageAggregate::new("full".to_string());
        for child in children {
            aggregate.record(child);
        }
        LanguageCompletenessView::from_aggregate(&aggregate.finish())
    };
    let not_selected = |label: &str| {
        LanguageAnalysisOutcomeV1::not_selected(
            label,
            1,
            "language not in the effective [languages].enabled set",
            "full",
        )
    };
    let coverage = UnavailableAdapterCoverage {
        named_paths: vec![
            "zpy/a.py".to_string(),
            "web/a.js".to_string(),
            "lib/A.pl".to_string(),
        ],
        ..Default::default()
    };
    // (case, view, document, expected language). Expectations are
    // literal and independent of the view code under test.
    let cases: Vec<(
        &str,
        Option<LanguageCompletenessView>,
        &str,
        Option<LanguageId>,
    )> = vec![
        (
            "python not selected",
            Some(view_of(vec![not_selected("python")])),
            "zpy/a.py",
            Some(LanguageId::Python),
        ),
        (
            "javascript alone not selected; the router sends .js to typescript",
            Some(view_of(vec![not_selected("javascript")])),
            "web/a.js",
            Some(LanguageId::TypeScript),
        ),
        (
            "perl adapter error beside its not-selected row",
            Some(view_of(vec![
                LanguageAnalysisOutcomeV1::from_diff_err(
                    LanguageId::Perl,
                    "boom".to_string(),
                    LanguageRunStatus::Unavailable,
                    "full",
                ),
                not_selected("perl"),
            ])),
            "lib/A.pl",
            Some(LanguageId::Perl),
        ),
        (
            "python adapter failed, not unselected",
            Some(view_of(vec![LanguageAnalysisOutcomeV1::from_diff_err(
                LanguageId::Python,
                "boom".to_string(),
                LanguageRunStatus::Failed,
                "full",
            )])),
            "zpy/a.py",
            None,
        ),
        (
            "sibling language not selected",
            Some(view_of(vec![not_selected("typescript")])),
            "zpy/a.py",
            None,
        ),
        ("no view", None, "zpy/a.py", None),
    ];
    for (case, view, document, expected) in cases {
        let actual = coverage.not_enabled_language(Path::new(document), view.as_ref());
        if actual != expected {
            return Err(format!("{case}: expected {expected:?}, got {actual:?}"));
        }
    }
    Ok(())
}

#[test]
fn root_authority_from_resolution_selects_only_an_absolute_directory() {
    let dir = std::env::temp_dir();
    let selected =
        WorkspaceRootAuthority::from_resolution(WorkspaceRootResolution::Selected(dir.clone()));
    assert_eq!(selected.state, WorkspaceRootState::SelectedSingleRoot);
    assert_eq!(selected.effective_root, Some(dir.clone()));

    let relative = WorkspaceRootAuthority::from_resolution(WorkspaceRootResolution::Selected(
        PathBuf::from("relative/root"),
    ));
    assert_eq!(relative.state, WorkspaceRootState::RootUnavailable);
    assert!(relative.effective_root.is_none());

    let missing = WorkspaceRootAuthority::from_resolution(WorkspaceRootResolution::Selected(
        dir.join("ripr-state-missing-root-3020"),
    ));
    assert_eq!(missing.state, WorkspaceRootState::RootUnavailable);
    assert!(!missing.allows_analysis());
}

#[test]
fn root_authority_from_resolution_keeps_ambiguity_only_for_valid_candidates() {
    let dir = std::env::temp_dir();
    let ambiguous =
        WorkspaceRootAuthority::from_resolution(WorkspaceRootResolution::Ambiguous(vec![
            dir.clone(),
            dir.clone(),
        ]));
    assert_eq!(ambiguous.state, WorkspaceRootState::WorkspaceAmbiguous);
    assert_eq!(ambiguous.candidate_roots.len(), 2);

    let invalid =
        WorkspaceRootAuthority::from_resolution(WorkspaceRootResolution::Ambiguous(vec![
            dir,
            PathBuf::from("relative"),
        ]));
    assert_eq!(invalid.state, WorkspaceRootState::RootUnavailable);
    assert!(invalid.candidate_roots.is_empty());

    let unavailable = WorkspaceRootAuthority::from_resolution(
        WorkspaceRootResolution::Unavailable("no folders".to_string()),
    );
    assert_eq!(unavailable.detail.as_deref(), Some("no folders"));
}

/// Overlong LSP character offsets clamp to the line end for every negotiated
/// encoding (#7316). Mid-character positions stay refused.
#[test]
fn overlong_incremental_character_offsets_clamp_to_line_end() -> Result<(), String> {
    let line = "abc";
    let past_end = 99u32;

    for encoding in [
        PositionEncodingKind::UTF8,
        PositionEncodingKind::UTF16,
        PositionEncodingKind::UTF32,
    ] {
        let end_units = if encoding == PositionEncodingKind::UTF8 {
            line.len() as u32
        } else if encoding == PositionEncodingKind::UTF16 {
            line.chars().map(|c| c.len_utf16()).sum::<usize>() as u32
        } else {
            line.chars().count() as u32
        };

        let apply_range = |start: u32, end: u32, insert: &str| -> Result<String, String> {
            let mut buffer = line.to_string();
            apply_document_content_changes(
                &mut buffer,
                vec![TextDocumentContentChangeEvent {
                    range: Some(tower_lsp_server::ls_types::Range {
                        start: Position {
                            line: 0,
                            character: start,
                        },
                        end: Position {
                            line: 0,
                            character: end,
                        },
                    }),
                    range_length: None,
                    text: insert.to_string(),
                }],
                &encoding,
            )
            .map_err(|()| format!("refused for {encoding:?} range {start}..{end}"))?;
            Ok(buffer)
        };

        // Overlong start only: insert at line end.
        assert_eq!(
            apply_range(past_end, end_units, "X")?,
            "abcX",
            "overlong start, {encoding:?}"
        );
        // Overlong end only: replace suffix from true start to clamped end.
        assert_eq!(
            apply_range(1, past_end, "X")?,
            "aX",
            "overlong end, {encoding:?}"
        );
        // Both overlong: zero-width insert at line end.
        assert_eq!(
            apply_range(past_end, past_end, "X")?,
            "abcX",
            "both overlong, {encoding:?}"
        );
    }

    // Mid-surrogate (UTF-16 code unit inside emoji) is still refused.
    let mut emoji = "a🎉b".to_string();
    let original = emoji.clone();
    let mid = apply_document_content_changes(
        &mut emoji,
        vec![TextDocumentContentChangeEvent {
            range: Some(tower_lsp_server::ls_types::Range {
                start: Position {
                    line: 0,
                    character: 2,
                },
                end: Position {
                    line: 0,
                    character: 3,
                },
            }),
            range_length: None,
            text: "X".to_string(),
        }],
        &PositionEncodingKind::UTF16,
    );
    assert!(mid.is_err());
    assert_eq!(emoji, original);

    Ok(())
}

/// A line past the document's last line defaults back to the document end,
/// as an overlong character defaults back to the line end. A client that
/// appends below the last line must not quarantine the document.
#[test]
fn incremental_line_past_end_clamps_to_document_end() -> Result<(), String> {
    let apply = |text: &str,
                 start: (u32, u32),
                 end: (u32, u32),
                 insert: &str,
                 encoding: &PositionEncodingKind|
     -> Result<String, String> {
        let mut buffer = text.to_string();
        apply_document_content_changes(
            &mut buffer,
            vec![TextDocumentContentChangeEvent {
                range: Some(tower_lsp_server::ls_types::Range {
                    start: Position {
                        line: start.0,
                        character: start.1,
                    },
                    end: Position {
                        line: end.0,
                        character: end.1,
                    },
                }),
                range_length: None,
                text: insert.to_string(),
            }],
            encoding,
        )
        .map_err(|()| format!("refused {start:?}..{end:?} on {text:?}"))?;
        Ok(buffer)
    };

    // Eleven lines ending in a newline; line 14 lies past the final line.
    let eleven: String = (0..11).map(|n| format!("// line {n}\n")).collect();
    for encoding in [
        PositionEncodingKind::UTF8,
        PositionEncodingKind::UTF16,
        PositionEncodingKind::UTF32,
    ] {
        assert_eq!(
            apply(&eleven, (14, 0), (14, 0), "// tail\n", &encoding)?,
            format!("{eleven}// tail\n"),
            "append past the last line, {encoding:?}"
        );
        // Past-end end with an in-document start replaces the suffix.
        assert_eq!(
            apply("ab\ncd", (1, 1), (9, 4), "X", &encoding)?,
            "ab\ncX",
            "past-end end, {encoding:?}"
        );
    }
    // Without a trailing terminator the clamp lands after the last
    // character, not at the start of a phantom line.
    assert_eq!(
        apply("abc", (9, 0), (9, 0), "X", &PositionEncodingKind::UTF16)?,
        "abcX"
    );
    // A past-end start with an in-document end is reversed and refused.
    let reversed = apply("ab\ncd", (9, 0), (0, 1), "X", &PositionEncodingKind::UTF16);
    assert!(reversed.is_err(), "reversed range applied: {reversed:?}");
    // The line clamp does not relax mid-surrogate refusal on a real line.
    let mid_surrogate = apply(
        "a\u{1F389}b",
        (0, 2),
        (5, 0),
        "X",
        &PositionEncodingKind::UTF16,
    );
    assert!(
        mid_surrogate.is_err(),
        "mid-surrogate start applied: {mid_surrogate:?}"
    );
    Ok(())
}

#[test]
fn batch_document_lookup_preserves_exact_alias_and_overflow_authority() -> Result<(), String> {
    let parse = |text: &str| text.parse::<Uri>().map_err(|e| e.to_string());
    let mut store = DocumentStore::default();
    let mut queries = Vec::new();
    for i in 0..192 {
        let uri = parse(&format!("file:///src/open-{i}.rs"))?;
        store
            .documents
            .insert(uri.clone(), clean_document_state(&uri, ""));
        queries.push(uri);
        queries.push(parse(&format!("file://localhost/src/open-{i}.rs"))?);
    }
    for i in 0..512 {
        queries.push(parse(&format!("file:///src/closed-{i}.rs"))?);
    }
    // Exact spelling beats the first alias; a third spelling uses the same
    // ordered winner as a single lookup. Unsupported authorities stay separate.
    let alias = parse("file://localhost/src/open-0.rs")?;
    let mut differently_versioned = clean_document_state(&alias, "");
    differently_versioned.version = Some(42);
    store.documents.insert(alias.clone(), differently_versioned);
    queries.extend([
        parse("file:///src/%6Fpen-0.rs")?,
        parse("file://server/src/open-0.rs")?,
    ]);
    #[cfg(unix)]
    {
        let bytes = parse("file:///src/%FF.rs")?;
        store
            .documents
            .insert(bytes.clone(), clean_document_state(&bytes, ""));
        queries.extend([
            parse("file://localhost/src/%ff.rs")?,
            parse("file:///src/%FE.rs")?,
        ]);
    }
    for overflow in [false, true] {
        store.untracked_overflow = overflow;
        let project = |state: std::borrow::Cow<'_, DocumentState>| {
            (
                state.uri.clone(),
                state.version,
                state.quarantine.as_ref().map(|q| q.reason),
            )
        };
        let start = std::time::Instant::now();
        let expected: Vec<_> = queries
            .iter()
            .map(|uri| store.state_or_untracked(uri).map(project))
            .collect();
        let single_elapsed = start.elapsed();
        let start = std::time::Instant::now();
        let mut lookup = store.batch_state_lookup();
        let indexed: Vec<_> = queries.iter().map(|uri| lookup(uri).map(project)).collect();
        eprintln!(
            "{} queries, {} stored, overflow={overflow}: per-URI scan {single_elapsed:?}, batch index {:?}",
            queries.len(),
            store.documents.len(),
            start.elapsed()
        );
        assert_eq!(indexed, expected);
        assert_eq!(lookup(&alias).and_then(|state| state.version), Some(42));
        let absent = parse("file:///src/absent.rs")?;
        assert_eq!(
            lookup(&absent).and_then(|state| state.quarantine.as_ref().map(|q| q.reason)),
            overflow.then_some(DocumentStalenessReason::DocumentStoreLimitReached)
        );
    }
    Ok(())
}

/// #18070 review: a write time alone can be preserved by a copy made after
/// the analysis started (Windows has no change time in std), so adoption
/// also needs a change or creation time, and every reported one must
/// predate the analysis start.
#[test]
fn persisted_timestamps_need_change_or_creation_evidence() -> Result<(), String> {
    let started = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let old = Some(started - Duration::from_secs(600));
    let new = Some(started + Duration::from_secs(5));
    let within_slack = Some(started - Duration::from_secs(1));
    let decide = |modified, changed, created| {
        persisted_timestamps_predate(
            started,
            PersistedTimestamps {
                modified,
                changed,
                created,
            },
        )
    };
    let cases = [
        ("old write, change and creation", old, old, old, true),
        ("old write and change, no creation", old, old, None, true),
        ("old write and creation, no change", old, None, old, true),
        ("copy: old write, new creation", old, None, new, false),
        ("copy: old write, new change", old, new, old, false),
        (
            "old write with no change or creation",
            old,
            None,
            None,
            false,
        ),
        ("new write", new, old, old, false),
        ("missing write", None, old, old, false),
        ("creation within the slack", old, None, within_slack, false),
    ];
    for (name, modified, changed, created, expected) in cases {
        if decide(modified, changed, created) != expected {
            return Err(format!("{name}: expected adoption {expected}"));
        }
    }
    Ok(())
}

#[test]
fn a_document_is_paused_while_its_file_is_missing() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-missing-document-{}", std::process::id()));
    let folder = dir.join("src");
    std::fs::create_dir_all(&folder).map_err(|err| format!("create: {err}"))?;
    let file = folder.join("lib.rs");
    std::fs::write(&file, "fn a() {}\n").map_err(|err| format!("write: {err}"))?;
    let uri = crate::lsp::uri::file_uri_for_path(&file)?;
    let folder_uri = crate::lsp::uri::file_uri_for_path(&folder)?;
    let mut documents = DocumentStore::default();
    documents.documents.insert(
        uri.clone(),
        DocumentState {
            path: file.clone(),
            ..clean_document_state(&uri, "fn a() {}\n")
        },
    );
    let reason = |documents: &DocumentStore| {
        documents
            .state_for_uri(&uri)
            .and_then(|state| state.quarantine.as_ref().map(|q| q.reason))
    };

    // A deletion event for a file that is still there marks nothing.
    assert!(documents.observe_watched_disk_state(&uri, true).is_empty());
    assert_eq!(reason(&documents), None);

    // The folder deleted as one entry reaches the document below it.
    std::fs::remove_dir_all(&folder).map_err(|err| format!("remove: {err}"))?;
    let changes = documents.observe_watched_disk_state(&folder_uri, true);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].transition, QuarantineTransition::Entered);
    assert_eq!(
        reason(&documents),
        Some(DocumentStalenessReason::DeletedOnDisk)
    );

    // A change event while the file is still gone lifts nothing.
    assert!(documents.observe_watched_disk_state(&uri, false).is_empty());

    // The same bytes back on disk: the buffer matches again.
    std::fs::create_dir_all(&folder).map_err(|err| format!("recreate: {err}"))?;
    std::fs::write(&file, "fn a() {}\n").map_err(|err| format!("rewrite: {err}"))?;
    let changes = documents.observe_watched_disk_state(&uri, false);
    assert_eq!(changes.len(), 1);
    assert_eq!(
        changes[0].transition,
        QuarantineTransition::Exited {
            was_disclosed: false
        }
    );

    // A client save writes the buffer back, so it lifts the mark itself.
    std::fs::remove_file(&file).map_err(|err| format!("remove again: {err}"))?;
    assert_eq!(documents.observe_watched_disk_state(&uri, true).len(), 1);
    documents.save(&uri, Some(digest_of("fn a() {}\n")), None);
    assert_eq!(
        reason(&documents),
        None,
        "saved bytes equal the analyzed ones"
    );

    std::fs::remove_dir_all(&dir).map_err(|err| format!("cleanup: {err}"))?;
    Ok(())
}
