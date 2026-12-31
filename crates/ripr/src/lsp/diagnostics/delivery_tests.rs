#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;

fn diagnostic(id: &str, line: u32) -> Diagnostic {
    Diagnostic {
        range: Range {
            start: Position { line, character: 0 },
            end: Position {
                line,
                character: 10,
            },
        },
        severity: Some(DiagnosticSeverity::INFORMATION),
        code: Some(NumberOrString::String("ripr-test".to_string())),
        code_description: None,
        source: Some("ripr".to_string()),
        message: format!("diagnostic {id}"),
        related_information: None,
        tags: None,
        data: Some(serde_json::json!({ "diagnostic_id": id })),
    }
}

#[test]
fn canonicalization_sorts_by_stable_diagnostic_id() -> Result<(), String> {
    let uri = "file:///workspace/src/lib.rs"
        .parse::<Uri>()
        .map_err(|err| format!("parse URI failed: {err}"))?;
    let batches = canonicalize_diagnostic_batches(vec![DiagnosticBatch {
        uri: uri.clone(),
        diagnostics: vec![diagnostic("b", 1), diagnostic("a", 2)],
    }]);
    let ids = batches
        .first()
        .ok_or_else(|| "missing batch".to_string())?
        .diagnostics
        .iter()
        .map(|diagnostic| {
            diagnostic
                .data
                .as_ref()
                .and_then(|data| data.get("diagnostic_id"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string()
        })
        .collect::<Vec<_>>();
    assert_eq!(ids, vec!["a", "b"]);
    Ok(())
}

fn snapshot_for_identity(
    root: &str,
    entries: &[(&str, Vec<Diagnostic>)],
) -> Result<AnalysisSnapshot, String> {
    let diagnostics_by_uri = entries
        .iter()
        .map(|(uri, diagnostics)| {
            uri.parse::<Uri>()
                .map(|uri| (uri, diagnostics.clone()))
                .map_err(|err| format!("parse snapshot URI failed: {err}"))
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    Ok(AnalysisSnapshot {
        root: PathBuf::from(root),
        rust_consumed_sources: Default::default(),
        input_identity: None,
        analyzed_head: None,
        base: Some("origin/main".to_string()),
        mode: crate::app::Mode::Draft,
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
        unavailable_adapter: crate::lsp::state::UnavailableAdapterCoverage::default(),
        untracked_routed_paths: Vec::new(),
        open_untracked_paths: Default::default(),
        language_view: None,
        rust_diagnostic_origins: Default::default(),
        start_here: None,
    })
}

#[test]
fn diagnostic_result_ids_ignore_equivalent_checkout_roots_and_time() -> Result<(), String> {
    let diagnostics = vec![diagnostic("same", 4)];
    let first = snapshot_for_identity(
        "/workspace-a",
        &[("file:///workspace-a/src/lib.rs", diagnostics.clone())],
    )?;
    let second = snapshot_for_identity(
        "/workspace-b",
        &[("file:///workspace-b/src/lib.rs", diagnostics)],
    )?;
    let first_uri = "file:///workspace-a/src/lib.rs"
        .parse::<Uri>()
        .map_err(|err| format!("parse first URI failed: {err}"))?;
    let second_uri = "file:///workspace-b/src/lib.rs"
        .parse::<Uri>()
        .map_err(|err| format!("parse second URI failed: {err}"))?;
    if document_diagnostic_result_id(&first, &first_uri)
        != document_diagnostic_result_id(&second, &second_uri)
    {
        return Err("equivalent roots changed the document result ID".to_string());
    }
    Ok(())
}

#[test]
fn workspace_result_identity_changes_only_for_a_semantic_document_change() -> Result<(), String> {
    let first = snapshot_for_identity(
        "/workspace",
        &[
            ("file:///workspace/src/a.rs", vec![diagnostic("a", 1)]),
            ("file:///workspace/src/b.rs", vec![diagnostic("b", 2)]),
        ],
    )?;
    let second = snapshot_for_identity(
        "/workspace",
        &[
            ("file:///workspace/src/a.rs", vec![diagnostic("a", 1)]),
            ("file:///workspace/src/b.rs", vec![diagnostic("b", 3)]),
        ],
    )?;
    let a_uri = "file:///workspace/src/a.rs"
        .parse::<Uri>()
        .map_err(|err| format!("parse URI failed: {err}"))?;
    if document_diagnostic_result_id(&first, &a_uri)
        != document_diagnostic_result_id(&second, &a_uri)
    {
        return Err("unaffected document result ID changed".to_string());
    }
    if workspace_diagnostic_result_id(&first) == workspace_diagnostic_result_id(&second) {
        return Err("workspace result ID ignored the changed document".to_string());
    }
    Ok(())
}

#[test]
fn diagnostic_result_ids_ignore_refresh_clock_and_attempt_snapshot_handle() -> Result<(), String> {
    let mut first = snapshot_for_identity(
        "/workspace",
        &[("file:///workspace/src/lib.rs", vec![diagnostic("same", 4)])],
    )?;
    first.refresh.generated_at = std::time::SystemTime::UNIX_EPOCH;
    first.refresh.duration = Some(std::time::Duration::from_millis(1));
    first.refresh.snapshot_id = None;
    let mut second = first.clone();
    second.refresh.generated_at = std::time::SystemTime::now();
    second.refresh.duration = Some(std::time::Duration::from_secs(9));
    second.refresh.snapshot_id = Some("attempt:refresh:9".to_string());
    let uri = "file:///workspace/src/lib.rs"
        .parse::<Uri>()
        .map_err(|err| format!("parse URI failed: {err}"))?;
    if document_diagnostic_result_id(&first, &uri) != document_diagnostic_result_id(&second, &uri) {
        return Err(
            "refresh clock or attempt snapshot_id entered the document result ID".to_string(),
        );
    }
    if workspace_diagnostic_result_id(&first) != workspace_diagnostic_result_id(&second) {
        return Err(
            "refresh clock or attempt snapshot_id entered the workspace result ID".to_string(),
        );
    }
    Ok(())
}

#[test]
fn producer_diagnostic_result_ids_satisfy_typed_identity_law() -> Result<(), String> {
    let snapshot = snapshot_for_identity(
        "/workspace",
        &[("file:///workspace/src/lib.rs", vec![diagnostic("same", 4)])],
    )?;
    let uri = "file:///workspace/src/lib.rs"
        .parse::<Uri>()
        .map_err(|err| format!("parse URI failed: {err}"))?;
    let document = document_diagnostic_result_id(&snapshot, &uri);
    let workspace = workspace_diagnostic_result_id(&snapshot);
    crate::domain::DiagnosticResultId::from_producer_id(&document)
        .map_err(|error| error.to_string())?;
    crate::domain::DiagnosticResultId::from_producer_id(&workspace)
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn diagnostic_result_ids_change_for_message_only_and_profile_changes() -> Result<(), String> {
    let first = snapshot_for_identity(
        "/workspace",
        &[("file:///workspace/src/lib.rs", vec![diagnostic("same", 4)])],
    )?;
    let mut message_changed = diagnostic("same", 4);
    message_changed.message = "diagnostic same but wording changed".to_string();
    let second = snapshot_for_identity(
        "/workspace",
        &[("file:///workspace/src/lib.rs", vec![message_changed])],
    )?;
    let mut profile_changed = snapshot_for_identity(
        "/workspace",
        &[("file:///workspace/src/lib.rs", vec![diagnostic("same", 4)])],
    )?;
    profile_changed.diagnostic_profile = LspDiagnosticProfile::Actionable;
    let uri = "file:///workspace/src/lib.rs"
        .parse::<Uri>()
        .map_err(|err| format!("parse URI failed: {err}"))?;
    if document_diagnostic_result_id(&first, &uri) == document_diagnostic_result_id(&second, &uri) {
        return Err("message-only change must invalidate the document result ID".to_string());
    }
    if document_diagnostic_result_id(&first, &uri)
        == document_diagnostic_result_id(&profile_changed, &uri)
    {
        return Err("diagnostic profile change must invalidate the document result ID".to_string());
    }
    Ok(())
}

#[test]
fn canonicalization_removes_exact_duplicate_payloads() -> Result<(), String> {
    let uri = "file:///workspace/src/lib.rs"
        .parse::<Uri>()
        .map_err(|err| format!("parse URI failed: {err}"))?;
    let repeated = diagnostic("same", 1);
    let batches = canonicalize_diagnostic_batches(vec![DiagnosticBatch {
        uri,
        diagnostics: vec![repeated.clone(), repeated],
    }]);
    assert_eq!(
        batches
            .first()
            .ok_or_else(|| "missing batch".to_string())?
            .diagnostics
            .len(),
        1
    );
    Ok(())
}

#[test]
fn normalized_payload_digest_ignores_equivalent_checkout_roots() -> Result<(), String> {
    let root_a = PathBuf::from("/tmp/ripr-root-a");
    let root_b = PathBuf::from("/tmp/ripr-root-b");
    let first = path_sensitive_diagnostic(&root_a)?;
    let second = path_sensitive_diagnostic(&root_b)?;

    assert_eq!(
        normalized_diagnostic_payload_digest(&root_a, &[first]),
        normalized_diagnostic_payload_digest(&root_b, &[second])
    );
    Ok(())
}

fn path_sensitive_diagnostic(root: &Path) -> Result<Diagnostic, String> {
    let mut diagnostic = diagnostic("root-independent", 1);
    let related_uri = file_uri_for_path(&root.join("tests/lib.rs"))?;
    diagnostic.related_information = Some(vec![DiagnosticRelatedInformation {
        location: Location {
            uri: related_uri,
            range: diagnostic.range,
        },
        message: "related test".to_string(),
    }]);
    diagnostic.data = Some(serde_json::json!({
        "diagnostic_id": "gap:stable",
        "source_range": { "file": root.join("src/lib.rs") },
        "gap_ledger": root.join("target/ripr/reports/gap.json"),
    }));
    Ok(diagnostic)
}
