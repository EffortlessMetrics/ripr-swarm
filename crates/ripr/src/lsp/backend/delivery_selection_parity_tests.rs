#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use tower_lsp_server::LspService;
use tower_lsp_server::ls_types::{
    DocumentDiagnosticParams, PartialResultParams, TextDocumentIdentifier,
    WorkspaceDiagnosticParams,
};

fn parity_uri(name: &str) -> Result<tower_lsp_server::ls_types::Uri, String> {
    format!("file:///workspace/src/{name}")
        .parse::<tower_lsp_server::ls_types::Uri>()
        .map_err(|err| format!("parse test URI: {err}"))
}

/// A gap-ledger diagnostic whose budget eligibility is explicit. The
/// `gap_id` data key keeps the snapshot consistency invariant
/// (findings + seams + gap diagnostics == diagnostic count) satisfiable
/// without fabricating findings.
fn parity_diagnostic(id: &str, eligible: bool) -> tower_lsp_server::ls_types::Diagnostic {
    tower_lsp_server::ls_types::Diagnostic {
        message: format!("diagnostic {id}"),
        data: Some(serde_json::json!({
            "diagnostic_id": id,
            "gap_id": id,
            "headline_eligible": eligible,
        })),
        ..Default::default()
    }
}

fn parity_workspace_diagnostics(
    documents: Vec<(
        tower_lsp_server::ls_types::Uri,
        Vec<tower_lsp_server::ls_types::Diagnostic>,
    )>,
) -> WorkspaceDiagnostics {
    let diagnostics_by_uri = documents.iter().cloned().collect::<BTreeMap<_, _>>();
    let batches = documents
        .into_iter()
        .map(|(uri, diagnostics)| DiagnosticBatch { uri, diagnostics })
        .collect();
    let snapshot = AnalysisSnapshot {
        root: PathBuf::from("/workspace"),
        rust_consumed_sources: Default::default(),
        input_identity: Some(
            crate::lsp::input_identity::LspAnalysisInputIdentity::from_refresh_inputs(
                PathBuf::from("/workspace"),
                1,
                &LspAnalysisConfig::default(),
            ),
        ),
        base: Some("origin/main".to_string()),
        mode: crate::app::Mode::Draft,
        refresh: crate::lsp::state::RefreshMetadata::default(),
        findings: Vec::new(),
        analysis_outcome: None,
        diagnostic_profile: LspDiagnosticProfile::Full,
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
    };
    WorkspaceDiagnostics { snapshot, batches }
}

fn parity_backend() -> Result<ParityHarness, String> {
    let (service, socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to start test runtime: {err}"))?;
    Ok(ParityHarness {
        service,
        _socket: socket,
        runtime,
    })
}

struct ParityHarness {
    service: tower_lsp_server::LspService<Backend>,
    // Keep the socket alive for the whole test so client log-message
    // disclosures have an open channel, mirroring the other LSP handler
    // tests in this crate.
    _socket: tower_lsp_server::ClientSocket,
    runtime: tokio::runtime::Runtime,
}

fn commit(
    backend: &Backend,
    diagnostics: WorkspaceDiagnostics,
) -> Result<AnalysisSnapshot, String> {
    backend
        .refresh_plan(diagnostics)
        .ok_or_else(|| "expected committed snapshot".to_string())?;
    backend
        .latest_analysis_snapshot()
        .ok_or_else(|| "expected latest analysis snapshot".to_string())
}

fn stored_selection(
    snapshot: &AnalysisSnapshot,
) -> Result<&crate::lsp::diagnostic_budget::DiagnosticDeliverySelection, String> {
    snapshot
        .delivery_selection
        .as_deref()
        .ok_or_else(|| "committed snapshot must carry a delivery selection".to_string())
}

fn applied_result(
    selection: &crate::lsp::diagnostic_budget::DiagnosticDeliverySelection,
) -> Result<&crate::lsp::diagnostic_budget::DiagnosticBudgetResult, String> {
    match &selection.outcome {
        DiagnosticDeliveryOutcome::Applied { result, .. } => Ok(result),
        DiagnosticDeliveryOutcome::Unavailable { detail, .. } => Err(format!(
            "expected applied selection, got unavailable: {detail}"
        )),
    }
}

fn diagnostic_ids(
    diagnostics: &[tower_lsp_server::ls_types::Diagnostic],
) -> Result<Vec<String>, String> {
    diagnostics
        .iter()
        .map(|diagnostic| {
            diagnostic
                .data
                .as_ref()
                .and_then(|data| data.get("diagnostic_id"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| format!("diagnostic missing diagnostic_id: {diagnostic:?}"))
        })
        .collect()
}

/// Pull one document through the real async `textDocument/diagnostic`
/// handler and return the served canonical ids plus the result id.
/// Typed delivery limitations are transport items, not canonical evidence.
fn pulled_document(
    backend: &Backend,
    runtime: &tokio::runtime::Runtime,
    uri: &tower_lsp_server::ls_types::Uri,
    previous_result_id: Option<String>,
) -> Result<(String, Vec<String>), String> {
    let report = runtime
        .block_on(backend.diagnostic(DocumentDiagnosticParams {
            text_document: TextDocumentIdentifier { uri: uri.clone() },
            identifier: None,
            previous_result_id,
            work_done_progress_params: Default::default(),
            partial_result_params: PartialResultParams::default(),
        }))
        .map_err(|err| format!("document pull failed: {err}"))?;
    let json = serde_json::to_value(report)
        .map_err(|err| format!("serialize document report failed: {err}"))?;
    if json.get("kind").and_then(serde_json::Value::as_str) != Some("full") {
        return Err(format!("expected full document report: {json}"));
    }
    let result_id = json
        .get("resultId")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "full document report did not carry resultId".to_string())?
        .to_string();
    let ids = json
        .get("items")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("full document report had no items array: {json}"))?
        .iter()
        .filter(|item| {
            item["code"] != super::super::diagnostic_catalog::DIAGNOSTIC_BUDGET_OMITTED_CODE
                && item["code"]
                    != super::super::diagnostic_catalog::DIAGNOSTIC_QUARANTINE_WITHDRAWN_CODE
        })
        .map(|item| {
            item.get("data")
                .and_then(|data| data.get("diagnostic_id"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| format!("pulled item missing diagnostic_id: {item}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((result_id, ids))
}

/// The push-side projection for one snapshot: exactly the computation the
/// publish loop performs per batch, read from the stored selection.
fn push_projection(snapshot: &AnalysisSnapshot) -> Result<BTreeMap<String, Vec<String>>, String> {
    let selection = stored_selection(snapshot)?;
    snapshot
        .diagnostics_by_uri
        .iter()
        .map(|(uri, diagnostics)| {
            diagnostic_ids(&selection.diagnostics_for_document(uri.as_str(), diagnostics))
                .map(|ids| (uri.as_str().to_string(), ids))
        })
        .collect()
}

fn sorted(ids: &[String]) -> Vec<String> {
    let mut sorted = ids.to_vec();
    sorted.sort();
    sorted
}

// Keep the payload oracles separate from the selected-ID-only tests.
mod analysis_pending_tests;
mod omission_tests;
mod quarantine_marker_tests;

#[test]
fn input_change_reset_clears_component_degradation_dedup() -> Result<(), String> {
    // #1997 review: the degradation-dedup state belongs to the old
    // input/root context; a suppressed signature must re-warn once in the
    // new context instead of staying silently suppressed.
    let harness = parity_backend()?;
    let backend = harness.service.inner();
    {
        let Ok(mut last) = backend.last_component_degradation.lock() else {
            return Err("dedup lock poisoned".to_string());
        };
        *last = Some("seam_inventory=failed:seam_inventory_failed:walk failed".to_string());
    }
    backend.reset_health_for_input_change();
    let cleared = backend
        .last_component_degradation
        .lock()
        .map(|last| last.is_none())
        .unwrap_or(false);
    if !cleared {
        return Err("input-change reset must clear the degradation dedup state".to_string());
    }
    Ok(())
}

#[test]
fn push_and_pull_serve_identical_selected_sets_for_one_snapshot() -> Result<(), String> {
    let harness = parity_backend()?;
    let backend = harness.service.inner();
    let runtime = &harness.runtime;
    let uri_a = parity_uri("a.rs")?;
    let uri_b = parity_uri("b.rs")?;
    let snapshot = commit(
        backend,
        parity_workspace_diagnostics(vec![
            (
                uri_a.clone(),
                vec![
                    parity_diagnostic("gap:a-1", true),
                    parity_diagnostic("gap:a-2", true),
                    parity_diagnostic("gap:a-3", true),
                ],
            ),
            (
                uri_b.clone(),
                vec![
                    parity_diagnostic("gap:b-1", true),
                    parity_diagnostic("gap:b-2", true),
                    parity_diagnostic("gap:b-advisory", false),
                ],
            ),
        ]),
    )?;
    let selection = stored_selection(&snapshot)?;
    let DiagnosticDeliveryOutcome::Applied {
        selected_ids_by_document,
        ..
    } = &selection.outcome
    else {
        return Err("expected applied selection".to_string());
    };
    let push = push_projection(&snapshot)?;

    // Item-level and per-document parity: the pull handler, the push
    // projection, and the stored per-document selected sets all agree.
    for uri in [&uri_a, &uri_b] {
        let (_, pull_ids) = pulled_document(backend, runtime, uri, None)?;
        let push_ids = push
            .get(uri.as_str())
            .ok_or_else(|| format!("push projection missing {}", uri.as_str()))?;
        if pull_ids != *push_ids {
            return Err(format!(
                "push/pull item parity failed for {}: pull={pull_ids:?} push={push_ids:?}",
                uri.as_str()
            ));
        }
        let stored = selected_ids_by_document
            .get(uri.as_str())
            .ok_or_else(|| format!("stored selection missing {}", uri.as_str()))?;
        if sorted(&pull_ids) != sorted(stored) {
            return Err(format!(
                "per-document membership parity failed for {}: pull={pull_ids:?} stored={stored:?}",
                uri.as_str()
            ));
        }
    }

    // The workspace pull handler agrees per document as well.
    let workspace = runtime
        .block_on(backend.workspace_diagnostic(WorkspaceDiagnosticParams {
            identifier: None,
            previous_result_ids: Vec::new(),
            work_done_progress_params: Default::default(),
            partial_result_params: PartialResultParams::default(),
        }))
        .map_err(|err| format!("workspace pull failed: {err}"))?;
    let workspace_json = serde_json::to_value(workspace)
        .map_err(|err| format!("serialize workspace report failed: {err}"))?;
    let items = workspace_json
        .get("items")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("workspace report had no items: {workspace_json}"))?;
    for item in items {
        let uri = item
            .get("uri")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("workspace item missing uri: {item}"))?;
        let ids = item
            .get("items")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| format!("workspace item missing diagnostics: {item}"))?
            .iter()
            .filter_map(|diagnostic| {
                diagnostic
                    .get("data")
                    .and_then(|data| data.get("diagnostic_id"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            })
            .collect::<Vec<_>>();
        let push_ids = push
            .get(uri)
            .ok_or_else(|| format!("push projection missing {uri}"))?;
        if ids != *push_ids {
            return Err(format!(
                "workspace pull diverged from push for {uri}: pull={ids:?} push={push_ids:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn hover_prefers_gap_diagnostic_over_overlapping_finding() -> Result<(), String> {
    let harness = parity_backend()?;
    let backend = harness.service.inner();
    let uri = parity_uri("pricing.rs")?;
    let mut finding = parity_diagnostic("finding:pricing", true);
    finding.range = tower_lsp_server::ls_types::Range::new(
        tower_lsp_server::ls_types::Position::new(0, 0),
        tower_lsp_server::ls_types::Position::new(0, 20),
    );
    let mut gap = finding.clone();
    gap.data = Some(serde_json::json!({
        "diagnostic_id": "gap:pricing",
        "source": "gap_decision_ledger",
        "gap_id": "gap:rust:pricing:threshold-boundary",
        "source_currentness": "candidate_current",
        "language": "rust",
        "language_status": "supported",
        "repairability": "actionable",
        "repair_route": "AddBoundaryAssertion"
    }));

    commit(
        backend,
        parity_workspace_diagnostics(vec![(uri.clone(), vec![finding, gap])]),
    )?;
    let params = HoverParams {
        text_document_position_params: tower_lsp_server::ls_types::TextDocumentPositionParams {
            text_document: tower_lsp_server::ls_types::TextDocumentIdentifier::new(uri),
            position: tower_lsp_server::ls_types::Position::new(0, 1),
        },
        work_done_progress_params: tower_lsp_server::ls_types::WorkDoneProgressParams::default(),
    };

    let hover = backend
        .hover_for_position(&params)
        .ok_or_else(|| "overlapping gap diagnostic should provide a hover".to_string())?;
    let hover_text = serde_json::to_string(&hover).map_err(|error| error.to_string())?;
    if !hover_text.contains("gap:rust:pricing:threshold-boundary") {
        return Err(format!(
            "overlapping gap diagnostic did not own the hover content: {hover_text}"
        ));
    }
    Ok(())
}

/// #15335: two statements removed together are projected onto one
/// current-file position, so their diagnostics overlap. The hover names
/// the old line of the finding it describes and lists the other removed
/// statement with its own old line.
#[test]
fn hover_over_removed_lines_sharing_a_position_names_every_old_line() -> Result<(), String> {
    let harness = parity_backend()?;
    let backend = harness.service.inner();
    let uri = parity_uri("pricing.rs")?;
    let removed = |id: &str, expression: &str, old_line: usize| {
        let mut finding = crate::lsp::tests::sample_finding();
        finding.id = id.to_string();
        finding.probe.expression = expression.to_string();
        finding.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
        finding.base_line = Some(old_line);
        finding
    };
    let diagnostic = |id: &str| tower_lsp_server::ls_types::Diagnostic {
        message: format!("diagnostic {id}"),
        data: Some(serde_json::json!({"finding_id": id})),
        range: tower_lsp_server::ls_types::Range::new(
            tower_lsp_server::ls_types::Position::new(3, 0),
            tower_lsp_server::ls_types::Position::new(3, 20),
        ),
        ..Default::default()
    };
    let mut diagnostics = parity_workspace_diagnostics(vec![(
        uri.clone(),
        vec![
            diagnostic("probe:removed:first"),
            diagnostic("probe:removed:second"),
        ],
    )]);
    diagnostics.snapshot.findings = vec![
        removed("probe:removed:first", "log.push(total);", 2),
        removed("probe:removed:second", "log.push(total * 2);", 3),
    ];
    commit(backend, diagnostics)?;
    let params = HoverParams {
        text_document_position_params: tower_lsp_server::ls_types::TextDocumentPositionParams {
            text_document: tower_lsp_server::ls_types::TextDocumentIdentifier::new(uri),
            position: tower_lsp_server::ls_types::Position::new(3, 1),
        },
        work_done_progress_params: tower_lsp_server::ls_types::WorkDoneProgressParams::default(),
    };
    let hover = backend
        .hover_for_position(&params)
        .ok_or_else(|| "removed findings should provide a hover".to_string())?;
    let tower_lsp_server::ls_types::HoverContents::Markup(markup) = hover.contents else {
        return Err("hover is not markdown".to_string());
    };
    let text = markup.value;
    for expected in [
        "not a candidate edit target (old line 2)",
        "## Other removed code at this position",
        "- old line 3: `log.push(total * 2);` (",
        "finding `probe:removed:second`",
    ] {
        if !text.contains(expected) {
            return Err(format!("hover lost `{expected}`:\n{text}"));
        }
    }
    Ok(())
}

/// #18014: removed code that holds backticks (a TypeScript template
/// literal) must not end the hover's code span early; the listed statement
/// sits in a span fenced by a longer backtick run, and the control above
/// keeps the single-backtick span of backtick-free code.
#[test]
fn hover_over_removed_template_literal_keeps_a_well_formed_code_span() -> Result<(), String> {
    let harness = parity_backend()?;
    let backend = harness.service.inner();
    let uri = parity_uri("pricing.rs")?;
    let removed = |id: &str, expression: &str, old_line: usize| {
        let mut finding = crate::lsp::tests::sample_finding();
        finding.id = id.to_string();
        finding.probe.expression = expression.to_string();
        finding.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
        finding.base_line = Some(old_line);
        finding
    };
    let diagnostic = |id: &str| tower_lsp_server::ls_types::Diagnostic {
        message: format!("diagnostic {id}"),
        data: Some(serde_json::json!({"finding_id": id})),
        range: tower_lsp_server::ls_types::Range::new(
            tower_lsp_server::ls_types::Position::new(3, 0),
            tower_lsp_server::ls_types::Position::new(3, 20),
        ),
        ..Default::default()
    };
    let mut diagnostics = parity_workspace_diagnostics(vec![(
        uri.clone(),
        vec![
            diagnostic("probe:removed:first"),
            diagnostic("probe:removed:second"),
        ],
    )]);
    diagnostics.snapshot.findings = vec![
        removed("probe:removed:first", "log.push(total);", 2),
        removed("probe:removed:second", "log.push(`total ${x}`);", 3),
    ];
    commit(backend, diagnostics)?;
    let params = HoverParams {
        text_document_position_params: tower_lsp_server::ls_types::TextDocumentPositionParams {
            text_document: tower_lsp_server::ls_types::TextDocumentIdentifier::new(uri),
            position: tower_lsp_server::ls_types::Position::new(3, 1),
        },
        work_done_progress_params: tower_lsp_server::ls_types::WorkDoneProgressParams::default(),
    };
    let hover = backend
        .hover_for_position(&params)
        .ok_or_else(|| "removed findings should provide a hover".to_string())?;
    let tower_lsp_server::ls_types::HoverContents::Markup(markup) = hover.contents else {
        return Err("hover is not markdown".to_string());
    };
    let text = markup.value;
    for expected in [
        "not a candidate edit target (old line 2)",
        "## Other removed code at this position",
        "- old line 3: ``log.push(`total ${x}`);`` (",
        "finding `probe:removed:second`",
    ] {
        if !text.contains(expected) {
            return Err(format!("hover lost `{expected}`:\n{text}"));
        }
    }
    Ok(())
}

#[test]
fn omitted_identities_and_reasons_are_shared_by_both_transports() -> Result<(), String> {
    let harness = parity_backend()?;
    let backend = harness.service.inner();
    let runtime = &harness.runtime;
    let uri = parity_uri("omitted.rs")?;
    let complete = vec![
        parity_diagnostic("gap:keep-1", true),
        parity_diagnostic("gap:drop-advisory", false),
        parity_diagnostic("gap:keep-2", true),
    ];
    let snapshot = commit(
        backend,
        parity_workspace_diagnostics(vec![(uri.clone(), complete.clone())]),
    )?;
    let selection = stored_selection(&snapshot)?;
    let result = applied_result(selection)?;
    let stored_omitted = result
        .omitted
        .iter()
        .map(|item| (item.canonical_id.clone(), item.reason))
        .collect::<BTreeMap<_, _>>();
    if stored_omitted.len() != 1
        || stored_omitted.get("gap:drop-advisory")
            != Some(&crate::lsp::diagnostic_budget::OmittedDiagnosticReason::ProfileFiltered)
    {
        return Err(format!(
            "expected one profile-filtered omission, got {stored_omitted:?}"
        ));
    }

    // Both transports leave exactly the stored omitted identities
    // unserved, with the stored reasons.
    let (_, pull_ids) = pulled_document(backend, runtime, &uri, None)?;
    let push = push_projection(&snapshot)?;
    let push_ids = push
        .get(uri.as_str())
        .ok_or_else(|| "push projection missing document".to_string())?;
    let complete_ids = diagnostic_ids(&complete)?;
    for (transport, served) in [("pull", &pull_ids), ("push", push_ids)] {
        let unserved = complete_ids
            .iter()
            .filter(|id| !served.contains(id))
            .cloned()
            .collect::<Vec<_>>();
        let stored = stored_omitted.keys().cloned().collect::<Vec<_>>();
        if unserved != stored {
            return Err(format!(
                "{transport} unserved identities diverge from stored omissions: unserved={unserved:?} stored={stored:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn workspace_status_discloses_withheld_owner_opt_out_findings() -> Result<(), String> {
    // #14136: the committed snapshot's withheld count reaches the
    // `ripr/workspaceStatus` payload with the shared reason token, and a
    // snapshot with nothing withheld reports a null reason.
    for (withheld, reason) in [
        (2usize, serde_json::json!("owner_mutants_skip")),
        (0usize, serde_json::Value::Null),
    ] {
        let harness = parity_backend()?;
        let backend = harness.service.inner();
        let mut diagnostics = parity_workspace_diagnostics(Vec::new());
        diagnostics.snapshot.owner_opt_out_findings = withheld;
        commit(backend, diagnostics)?;
        let status = backend
            .commands()
            .collect_workspace_status()
            .ok_or_else(|| "expected workspace status".to_string())?;
        let section = &status["diagnostics"];
        if section["owner_opt_out_findings"] != serde_json::json!(withheld)
            || section["owner_opt_out_reason"] != reason
        {
            return Err(format!(
                "workspace status diverged from the committed snapshot for {withheld} withheld: {section}"
            ));
        }
    }
    Ok(())
}

#[test]
fn pull_after_budget_limits_discloses_the_push_overflow_state_and_route() -> Result<(), String> {
    let harness = parity_backend()?;
    let backend = harness.service.inner();
    let runtime = &harness.runtime;
    let uri = parity_uri("overflow.rs")?;
    let diagnostics = (0..60)
        .map(|index| parity_diagnostic(&format!("gap:overflow-{index:02}"), true))
        .collect::<Vec<_>>();
    let snapshot = commit(
        backend,
        parity_workspace_diagnostics(vec![(uri.clone(), diagnostics)]),
    )?;
    let selection = stored_selection(&snapshot)?;
    let result = applied_result(selection)?;
    if !result.overflowed
        || !result
            .overflow_reasons
            .contains(&crate::lsp::diagnostic_budget::DiagnosticOverflowReason::DocumentItemLimit)
    {
        return Err(format!("expected document-limit overflow, got {result:?}"));
    }
    let route = result.continuation_or_inspect_route.clone();

    // Push disclosure state.
    let DiagnosticDeliveryOutcome::Applied {
        document_by_canonical_id,
        ..
    } = &selection.outcome
    else {
        return Err("expected applied selection".to_string());
    };
    let push_disclosure =
        push_budget_omission_disclosure(result, &selection.budget, document_by_canonical_id)
            .ok_or_else(|| "overflowed push publication must disclose".to_string())?;
    let push_payload: serde_json::Value = serde_json::from_str(
        &push_disclosure[push_disclosure
            .find('{')
            .ok_or_else(|| "push disclosure missing JSON payload".to_string())?..],
    )
    .map_err(|err| format!("parse push disclosure failed: {err}"))?;
    if push_payload["overflow_reasons"] != serde_json::json!(["document_item_limit"])
        || push_payload["continuation_or_inspect_route"] != serde_json::json!(route)
    {
        return Err(format!(
            "push disclosure overflow state mismatch: {push_payload}"
        ));
    }

    // Pull serves the same bounded set and discloses the same state and
    // retrieval route.
    let (result_id, pull_ids) = pulled_document(backend, runtime, &uri, None)?;
    if pull_ids.len() != result.selected.len() {
        return Err(format!(
            "pull must serve the stored selected set: pull={} selected={}",
            pull_ids.len(),
            result.selected.len()
        ));
    }
    let pull_disclosure = pull_delivery_disclosure(&snapshot)
        .ok_or_else(|| "overflowed pull delivery must disclose".to_string())?;
    for expected in ["partial", route.as_str(), "document_item_limit"] {
        if !pull_disclosure.contains(expected) {
            return Err(format!(
                "pull disclosure missing `{expected}`: {pull_disclosure}"
            ));
        }
    }

    // The workspace-status projection mirrors the same stored overflow
    // state and retrieval route.
    let status = backend
        .commands()
        .collect_workspace_status()
        .ok_or_else(|| "expected workspace status".to_string())?;
    if status["diagnostic_budget"]["overflowed"] != serde_json::json!(true)
        || status["diagnostic_budget"]["overflow_reasons"]
            != serde_json::json!(["document_item_limit"])
        || status["diagnostic_budget"]["continuation_or_inspect_route"] != serde_json::json!(route)
    {
        return Err(format!(
            "workspace-status budget projection diverged from the stored selection: {status}"
        ));
    }

    // The overflow is never hidden by an unchanged report: a repeated
    // equivalent pull returns `unchanged` against the served identity.
    let second = runtime
        .block_on(backend.diagnostic(DocumentDiagnosticParams {
            text_document: TextDocumentIdentifier { uri: uri.clone() },
            identifier: None,
            previous_result_id: Some(result_id),
            work_done_progress_params: Default::default(),
            partial_result_params: PartialResultParams::default(),
        }))
        .map_err(|err| format!("second pull failed: {err}"))?;
    let second_json = serde_json::to_value(second)
        .map_err(|err| format!("serialize second report failed: {err}"))?;
    if second_json.get("kind").and_then(serde_json::Value::as_str) != Some("unchanged") {
        return Err(format!(
            "expected unchanged report for the same selection: {second_json}"
        ));
    }
    Ok(())
}

#[test]
fn zero_selection_snapshot_serves_nothing_on_both_transports_and_discloses() -> Result<(), String> {
    let harness = parity_backend()?;
    let backend = harness.service.inner();
    let runtime = &harness.runtime;
    let uri = parity_uri("zero.rs")?;
    let snapshot = commit(
        backend,
        parity_workspace_diagnostics(vec![(
            uri.clone(),
            vec![
                parity_diagnostic("gap:advisory-1", false),
                parity_diagnostic("gap:advisory-2", false),
            ],
        )]),
    )?;
    let selection = stored_selection(&snapshot)?;
    let result = applied_result(selection)?;
    if !result.selected.is_empty() || result.total_canonical_items != 2 {
        return Err(format!(
            "expected a legitimately empty selection over two items, got {result:?}"
        ));
    }

    // Pull serves nothing.
    let (_, pull_ids) = pulled_document(backend, runtime, &uri, None)?;
    if !pull_ids.is_empty() {
        return Err(format!(
            "zero-selection pull must serve nothing: {pull_ids:?}"
        ));
    }
    // Push publishes nothing.
    let push = push_projection(&snapshot)?;
    let push_ids = push
        .get(uri.as_str())
        .ok_or_else(|| "push projection missing document".to_string())?;
    if !push_ids.is_empty() {
        return Err(format!(
            "zero-selection push must publish nothing: {push_ids:?}"
        ));
    }
    // Both transports disclose the collapsed selection with the retrieval
    // route.
    let pull_disclosure = pull_delivery_disclosure(&snapshot)
        .ok_or_else(|| "zero-selection pull delivery must disclose".to_string())?;
    for expected in [
        "served zero of 2 items",
        result.continuation_or_inspect_route.as_str(),
    ] {
        if !pull_disclosure.contains(expected) {
            return Err(format!(
                "pull zero-selection disclosure missing `{expected}`: {pull_disclosure}"
            ));
        }
    }
    let push_message = push_budget_zero_selection_log_message(result);
    if !push_message.contains("selected zero of 2 items") {
        return Err(format!(
            "push zero-selection disclosure mismatch: {push_message}"
        ));
    }
    Ok(())
}

#[test]
fn pull_reads_the_stored_selection_without_reevaluating_the_budget() -> Result<(), String> {
    let harness = parity_backend()?;
    let backend = harness.service.inner();
    let runtime = &harness.runtime;
    let uri = parity_uri("stored.rs")?;
    let mut workspace = parity_workspace_diagnostics(vec![(
        uri.clone(),
        vec![
            parity_diagnostic("gap:stored-1", true),
            parity_diagnostic("gap:stored-2", true),
        ],
    )]);
    // A selection computed under a tighter budget than the default: one
    // selected item instead of two. If the pull path re-evaluated the
    // budget with the default limits it would serve both items.
    let tight_budget = crate::lsp::diagnostic_budget::DiagnosticBudget {
        max_items_per_document: 1,
        ..crate::lsp::diagnostic_budget::DiagnosticBudget::default()
    };
    let injected = Arc::new(
        crate::lsp::diagnostic_budget::DiagnosticDeliverySelection::evaluate(
            &workspace.snapshot.diagnostics_by_uri,
            &tight_budget,
            "test-tight-profile",
            "test-tight-evidence",
        ),
    );
    let injected_result = applied_result(&injected)?;
    if injected_result.selected.len() != 1 {
        return Err(format!(
            "tight budget must select exactly one item: {injected_result:?}"
        ));
    }
    let expected_served = injected_result.selected[0].canonical_id.clone();
    workspace.snapshot.delivery_selection = Some(Arc::clone(&injected));

    let snapshot = commit(backend, workspace)?;
    let committed = stored_selection(&snapshot)?;
    // The committed selection is the injected one — stored, not recomputed.
    let committed_arc = snapshot
        .delivery_selection
        .as_ref()
        .ok_or_else(|| "committed snapshot lost its selection".to_string())?;
    if !Arc::ptr_eq(committed_arc, &injected) {
        return Err("commit replaced the stored selection instead of retaining it".to_string());
    }
    let committed_result = applied_result(committed)?;
    if !committed_result
        .snapshot_profile_budget_identity
        .contains("test-tight-profile")
    {
        return Err(format!(
            "committed selection identity is not the injected one: {}",
            committed_result.snapshot_profile_budget_identity
        ));
    }

    let (_, pull_ids) = pulled_document(backend, runtime, &uri, None)?;
    if pull_ids != vec![expected_served.clone()] {
        return Err(format!(
            "pull must serve the stored selection, not a re-evaluated budget: pull={pull_ids:?} stored=[{expected_served}]"
        ));
    }

    // Sanity: the default budget would have served both items, so serving
    // exactly the stored one-item set is only possible by reading the
    // stored selection.
    let default_evaluation = crate::lsp::diagnostic_budget::DiagnosticDeliverySelection::evaluate(
        &snapshot.diagnostics_by_uri,
        &crate::lsp::diagnostic_budget::DiagnosticBudget::default(),
        "test-default-profile",
        "test-default-evidence",
    );
    if applied_result(&default_evaluation)?.selected.len() != 2 {
        return Err("default budget must select both items in this fixture".to_string());
    }
    Ok(())
}
