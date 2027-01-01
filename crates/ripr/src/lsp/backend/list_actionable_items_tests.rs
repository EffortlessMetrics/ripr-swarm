#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use crate::lsp::diagnostic_budget::{
    DiagnosticBudget, DiagnosticDeliverySelection, DiagnosticDeliveryUnavailableReason,
};
use crate::lsp::state::RefreshMetadata;
use tower_lsp_server::LspService;
use tower_lsp_server::ls_types::{Diagnostic, Uri};

/// #5994: a worktree-diff session's `ripr.collectContext` must ship an
/// explain command that re-selects its own finding. The LSP analyzes
/// staged and unstaged tracked edits, so the witness command carries
/// `--worktree` with the session root — the same diff-source-aware
/// override the CLI context route applies (#4909). The previously
/// hardcoded domain command (`ripr explain --root . <id>`) exited 2 with
/// "no finding matched" because the committed default-branch diff never
/// saw the finding.
#[test]
fn collect_context_packet_witness_command_replays_the_worktree_session() -> Result<(), String> {
    let harness = handler_harness()?;
    let mut snapshot = snapshot_with_selection(None);
    let mut finding = crate::lsp::tests::sample_finding();
    finding.probe.location.file = PathBuf::from("/workspace/src/main.rs");
    snapshot.findings = vec![finding];
    install_snapshot(&harness, snapshot)?;

    let args_value = serde_json::json!({ "finding_id": "probe:pricing:88:predicate" });
    let packet = harness
        .runtime
        .block_on(
            harness
                .service
                .inner()
                .commands()
                .collect_context_packet(&[args_value]),
        )
        .ok_or_else(|| "expected context packet for the session finding".to_string())?;

    let command = packet["witness"]["explain_command"]
        .as_str()
        .ok_or_else(|| format!("packet must embed a witness command: {packet}"))?;
    // `/workspace` binds through the shared root rule (#3948); on Windows
    // it is not absolute and gains the current drive.
    let root = loop_commands::shell_arg(&loop_commands::bound_root("/workspace"));
    assert_eq!(
        command,
        format!("ripr explain --root {root} --worktree probe:pricing:88:predicate"),
        "the packet's own command must replay the session's worktree diff source"
    );
    // The packet location renders through the shared finding-location
    // owner (#5996): the same string the check/context/MCP surfaces emit.
    assert_eq!(packet["probe"]["file"], "./src/main.rs");
    Ok(())
}

struct HandlerHarness {
    service: LspService<Backend>,
    // Keep the socket alive for the whole test, mirroring the other LSP
    // handler test harnesses in this crate.
    _socket: tower_lsp_server::ClientSocket,
    runtime: tokio::runtime::Runtime,
}

fn handler_harness() -> Result<HandlerHarness, String> {
    let (service, socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("failed to start test runtime: {error}"))?;
    Ok(HandlerHarness {
        service,
        _socket: socket,
        runtime,
    })
}

fn snapshot_with_selection(selection: Option<DiagnosticDeliverySelection>) -> AnalysisSnapshot {
    AnalysisSnapshot {
        root: PathBuf::from("/workspace"),
        rust_consumed_sources: Default::default(),
        input_identity: None,
        base: Some("main".to_string()),
        mode: crate::app::Mode::Draft,
        refresh: RefreshMetadata {
            snapshot_id: Some("snapshot:test-handler".to_string()),
            ..RefreshMetadata::default()
        },
        findings: Vec::new(),
        analysis_outcome: None,
        diagnostic_profile: LspDiagnosticProfile::Full,
        classified_seams: Vec::new(),
        repair_card_candidate_seams: None,
        gap_artifacts: Vec::new(),
        gap_artifact_rejections: Vec::new(),
        harness_facts: crate::lsp::state::HarnessFactsOnSnapshot::NotRegistered,
        diagnostics_by_uri: BTreeMap::new().into(),
        diagnostic_uri_index: None,
        delivery_selection: selection.map(Arc::new),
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
    }
}

fn install_snapshot(harness: &HandlerHarness, snapshot: AnalysisSnapshot) -> Result<(), String> {
    *harness
        .service
        .inner()
        .latest_analysis
        .lock()
        .map_err(|error| format!("latest analysis lock poisoned: {error}"))? =
        Some(Arc::new(snapshot));
    Ok(())
}

/// #14099: the related-test set that routes a watched-file event comes
/// from the committed snapshot's findings. Without that wiring a rewrite
/// of a test the snapshot never captured schedules nothing, however
/// correct the classifier is on its own.
#[test]
fn watched_event_for_an_uncaptured_related_test_refreshes_from_the_committed_snapshot()
-> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-related-test-drift-{}", std::process::id()));
    std::fs::create_dir_all(root.join("tests")).map_err(|err| err.to_string())?;
    for name in ["tests/listed.rs", "tests/unlisted.rs"] {
        std::fs::write(root.join(name), "fn t() {}\n").map_err(|err| err.to_string())?;
    }
    let harness = handler_harness()?;
    let mut finding = crate::lsp::tests::sample_finding();
    finding.related_tests = vec![crate::domain::RelatedTest {
        name: "discount_applies".to_string(),
        file: PathBuf::from("tests/listed.rs"),
        line: 1,
        oracle: None,
        oracle_kind: crate::domain::OracleKind::Unknown,
        oracle_strength: crate::domain::OracleStrength::Weak,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }];
    let mut snapshot = snapshot_with_selection(None);
    snapshot.root = root.clone();
    snapshot.findings = vec![finding];
    install_snapshot(&harness, snapshot)?;

    let changed = |name: &str| -> Result<Vec<FileEvent>, String> {
        Ok(vec![FileEvent {
            uri: crate::lsp::uri::file_uri_for_path(&root.join(name))?,
            typ: tower_lsp_server::ls_types::FileChangeType::CHANGED,
        }])
    };
    let backend = harness.service.inner();
    let refreshed = |name: &str| -> Result<bool, String> {
        Ok(backend
            .watched_file_change_kinds(&changed(name)?)
            .diagnostics_input_changed)
    };
    let listed = refreshed("tests/listed.rs");
    let unlisted = refreshed("tests/unlisted.rs");
    let _removed = std::fs::remove_dir_all(&root);
    assert!(listed?, "a related test the snapshot lists must refresh");
    assert!(!unlisted?, "a test no committed finding lists must not");
    Ok(())
}

/// The negotiated client profile reaches the real `codeLens` handler:
/// a client advertising `ripr.openRelatedTest` gets a navigating lens, a
/// client that advertised nothing keeps the refresh lens.
#[test]
fn code_lens_handler_uses_the_negotiated_client_profile() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-lens-handler-{}", std::process::id()));
    std::fs::create_dir_all(root.join("tests")).map_err(|err| err.to_string())?;
    std::fs::write(root.join("tests/lib.rs"), "fn t() {}\n").map_err(|err| err.to_string())?;
    let lens_command = |commands: &[&str]| -> Result<String, String> {
        let harness = handler_harness()?;
        let params: InitializeParams = serde_json::from_value(serde_json::json!({
            "capabilities": { "experimental": { "riprEditor": {
                "version": "0.10.0", "commands": commands, "guardedTestEdit": false
            } } }
        }))
        .map_err(|err| err.to_string())?;
        harness
            .runtime
            .block_on(harness.service.inner().initialize(params))
            .map_err(|err| format!("initialize failed: {err}"))?;
        let mut finding = crate::lsp::tests::sample_finding();
        finding.probe.location.file = PathBuf::from("src/pricing.rs");
        finding.related_tests = vec![crate::domain::RelatedTest {
            name: "discount_applies".to_string(),
            file: PathBuf::from("tests/lib.rs"),
            line: 3,
            oracle: None,
            oracle_kind: crate::domain::OracleKind::Unknown,
            oracle_strength: crate::domain::OracleStrength::Weak,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }];
        let mut snapshot = snapshot_with_selection(None);
        snapshot.root = root.clone();
        snapshot.findings = vec![finding];
        install_snapshot(&harness, snapshot)?;
        let uri = crate::lsp::uri::file_uri_for_path(&root.join("src/pricing.rs"))
            .map_err(|err| err.to_string())?;
        let lenses = harness
            .runtime
            .block_on(harness.service.inner().code_lens(CodeLensParams {
                text_document: tower_lsp_server::ls_types::TextDocumentIdentifier { uri },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            }))
            .map_err(|err| format!("codeLens failed: {err}"))?
            .ok_or("codeLens returned null")?;
        let [lens] = lenses.as_slice() else {
            return Err(format!("expected one lens, got {lenses:?}"));
        };
        lens.command
            .as_ref()
            .map(|command| command.command.clone())
            .ok_or_else(|| "lens has no command".to_string())
    };
    let navigating = lens_command(&["ripr.openRelatedTest"])?;
    if navigating != "ripr.openRelatedTest" {
        return Err(format!(
            "negotiated profile must reach the lens: {navigating}"
        ));
    }
    let generic = lens_command(&[])?;
    if generic != REFRESH_COMMAND {
        return Err(format!("a generic client must keep refresh: {generic}"));
    }
    Ok(())
}

fn call_handler(harness: &HandlerHarness) -> Result<serde_json::Value, String> {
    harness
        .runtime
        .block_on(
            harness
                .service
                .inner()
                .ripr_list_actionable_items(serde_json::Value::Null),
        )
        .map_err(|error| format!("handler returned an LSP error: {error}"))?
        .ok_or_else(|| "handler returned no payload".to_string())
}

/// A gap-ledger diagnostic whose budget eligibility is explicit, matching
/// the delivery-selection parity fixtures.
fn actionable_diagnostic(id: &str) -> Diagnostic {
    Diagnostic {
        message: format!("diagnostic {id}"),
        data: Some(serde_json::json!({
            "diagnostic_id": id,
            "gap_id": id,
            "headline_eligible": true,
        })),
        ..Default::default()
    }
}

/// A real `Applied` selection produced by the shared budget evaluator
/// over one actionable diagnostic — no fabricated budget result.
fn applied_selection() -> Result<DiagnosticDeliverySelection, String> {
    let uri = "file:///workspace/src/lib.rs"
        .parse::<Uri>()
        .map_err(|error| format!("parse test URI: {error}"))?;
    let mut diagnostics_by_uri = BTreeMap::new();
    diagnostics_by_uri.insert(uri, vec![actionable_diagnostic("gap:1")]);
    Ok(DiagnosticDeliverySelection::evaluate(
        &diagnostics_by_uri,
        &DiagnosticBudget::default(),
        "snapshot:test-profile",
        "evidence:test",
    ))
}

/// A real `Applied` selection over no diagnostics at all: the shape a
/// zero-finding (or empty-scope) snapshot commits with.
fn zero_item_applied_selection() -> DiagnosticDeliverySelection {
    DiagnosticDeliverySelection::evaluate(
        &BTreeMap::new(),
        &DiagnosticBudget::default(),
        "snapshot:test-empty",
        "evidence:test-empty",
    )
}

/// A validated `no_scope` outcome fixture: every count zero by contract.
fn no_scope_outcome() -> Result<crate::analysis_outcome::AnalysisOutcome, String> {
    crate::analysis_outcome::AnalysisOutcome::new(
        crate::analysis_outcome::AnalysisOutcomeKind::NoScope,
        crate::analysis_outcome::AnalysisIdentity::default(),
        crate::analysis_outcome::AnalysisOutcomeCounts::default(),
        Vec::new(),
    )
    .map_err(|error| format!("no_scope fixture: {error}"))
}

/// A session configuration that names a requested base, for the
/// requested-base disclosure control.
fn requested_base_config() -> crate::lsp::config::LspAnalysisConfig {
    crate::lsp::config::LspAnalysisConfig {
        base_ref: Some("origin/main".to_string()),
        ..crate::lsp::config::LspAnalysisConfig::default()
    }
}

#[test]
fn list_actionable_items_without_snapshot_fails_closed() -> Result<(), String> {
    let harness = handler_harness()?;
    let response = call_handler(&harness)?;

    assert_eq!(response["error"]["kind"], "no_snapshot");
    assert_eq!(response["error"]["recovery_route"], "refresh");
    assert!(response["error"]["message"].is_string());
    // An error response must not present a snapshot identity.
    assert!(response.get("snapshot_id").is_none());
    assert!(response.get("kind").is_none());
    Ok(())
}

#[test]
fn list_actionable_items_analysis_in_flight_fails_closed() -> Result<(), String> {
    let harness = handler_harness()?;
    install_snapshot(&harness, snapshot_with_selection(None))?;
    let response = call_handler(&harness)?;

    assert_eq!(response["error"]["kind"], "analysis_in_flight");
    assert_eq!(response["error"]["recovery_route"], "refresh");
    assert!(response["error"]["message"].is_string());
    assert!(response.get("snapshot_id").is_none());
    Ok(())
}

#[test]
fn list_actionable_items_unavailable_delivery_fails_closed() -> Result<(), String> {
    let selection = DiagnosticDeliverySelection {
        budget: DiagnosticBudget::default(),
        outcome: DiagnosticDeliveryOutcome::Unavailable {
            reason: DiagnosticDeliveryUnavailableReason::Evaluation,
            detail: "test fixture: budget evaluation rejected".to_string(),
        },
    };
    let harness = handler_harness()?;
    install_snapshot(&harness, snapshot_with_selection(Some(selection)))?;
    let response = call_handler(&harness)?;

    assert_eq!(response["error"]["kind"], "analysis_in_flight");
    assert_eq!(response["error"]["recovery_route"], "refresh");
    assert!(
        response["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("unavailable"))
    );
    assert!(response.get("snapshot_id").is_none());
    Ok(())
}

#[test]
fn list_actionable_items_applied_returns_bounded_envelope() -> Result<(), String> {
    let harness = handler_harness()?;
    install_snapshot(
        &harness,
        snapshot_with_selection(Some(applied_selection()?)),
    )?;
    let response = call_handler(&harness)?;

    assert_eq!(response["kind"], "actionable_items");
    assert_eq!(response["status"], "ok");
    // The interim generation identity propagates from the committed
    // snapshot (see the handler's interim-binding comment; the immutable
    // #1602 handle contract is a later slice).
    assert_eq!(response["snapshot_id"], "snapshot:test-handler");
    // The seam continuation identity (#6848 review): exactly the value
    // `seam_command_stale_reason` compares a cited `evidence_identity`
    // against, so a listed seam id plus this field resolves through the
    // collectContext seam route.
    assert_eq!(
        response["seam_evidence_identity"],
        serde_json::json!({ "snapshot_id": "snapshot:test-handler" })
    );
    assert_eq!(response["selected_count"], 1);
    assert_eq!(response["omitted_count"], 0);
    assert_eq!(response["total_count"], 1);
    assert_eq!(
        response["selected"],
        serde_json::json!([{
            "canonical_id": "gap:1",
            "document": "file:///workspace/src/lib.rs",
        }])
    );
    assert_eq!(response["omitted"], serde_json::json!([]));
    assert_eq!(response["omitted_truncated"], false);
    assert!(
        response["budget_identity"]
            .as_str()
            .is_some_and(|identity| identity.contains("snapshot:test-profile"))
    );
    assert_eq!(response["complete_evidence_identity"], "evidence:test");
    assert_eq!(
        response["continuation_or_inspect_route"],
        "ripr/listActionableItems"
    );
    // Read-only invariants are part of every success envelope.
    assert_eq!(response["allowed_edit_surface"], "read_only");
    assert_eq!(
        response["must_not_change"],
        serde_json::json!(["source_edits", "workspace_edit", "autonomous_repair"])
    );
    assert!(response.get("error").is_none());
    Ok(())
}

/// Omitted items are listed with their reason and capped; the count
/// still reports every omitted item.
#[test]
fn list_actionable_items_lists_omitted_items_up_to_the_cap() -> Result<(), String> {
    let uri = "file:///workspace/src/lib.rs"
        .parse::<Uri>()
        .map_err(|error| format!("parse test URI: {error}"))?;
    let total = LIST_ACTIONABLE_OMITTED_MAX + 2;
    let diagnostics = (0..total)
        .map(|index| actionable_diagnostic(&format!("gap:{index:04}")))
        .collect::<Vec<_>>();
    let mut diagnostics_by_uri = BTreeMap::new();
    diagnostics_by_uri.insert(uri, diagnostics);
    let budget = DiagnosticBudget {
        max_items_per_document: 1,
        max_items_per_workspace_response: 1,
        ..DiagnosticBudget::default()
    };
    let selection = DiagnosticDeliverySelection::evaluate(
        &diagnostics_by_uri,
        &budget,
        "snapshot:test-profile",
        "evidence:test",
    );
    let harness = handler_harness()?;
    install_snapshot(&harness, snapshot_with_selection(Some(selection)))?;
    let response = call_handler(&harness)?;

    assert_eq!(response["selected_count"], 1);
    assert_eq!(response["omitted_count"], total - 1);
    let omitted = response["omitted"]
        .as_array()
        .ok_or("omitted must be an array")?;
    assert_eq!(omitted.len(), LIST_ACTIONABLE_OMITTED_MAX);
    assert_eq!(response["omitted_truncated"], true);
    assert!(
        omitted
            .iter()
            .all(|item| item["reason"] == "document_item_limit"
                && item["canonical_id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("gap:"))),
        "every omitted item names its id and reason: {omitted:?}"
    );
    Ok(())
}

/// The actionable profile hides a candidate gap with no repair route (an
/// new function no test calls is the common case); the list names it with an
/// id `ripr.collectContext` takes. Exposed and base-side findings, and
/// every finding under the full profile, are not listed.
#[test]
fn list_actionable_items_names_gaps_the_actionable_profile_hides() -> Result<(), String> {
    let hidden = crate::lsp::tests::sample_finding();
    let mut exposed = hidden.clone();
    exposed.id = "probe:pricing:90:predicate".to_string();
    exposed.class = crate::domain::ExposureClass::Exposed;
    let mut base_side = hidden.clone();
    base_side.id = "probe:pricing:92:predicate".to_string();
    base_side.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    let mut unknown = hidden.clone();
    unknown.id = "probe:pricing:94:predicate".to_string();
    unknown.class = crate::domain::ExposureClass::StaticUnknown;
    // Two members of one canonical gap count once, as one diagnostic would.
    let mut grouped_first = hidden.clone();
    grouped_first.id = "probe:pricing:96:predicate".to_string();
    grouped_first.probe.location.line = 96;
    grouped_first.canonical_gap = Some(crate::lsp::tests::sample_canonical_gap());
    let mut grouped_second = grouped_first.clone();
    grouped_second.id = "probe:pricing:97:predicate".to_string();
    grouped_second.probe.location.line = 97;
    // An unknown-class member inside the same unpublished canonical
    // group: it is represented by no published diagnostic (the group is
    // not visible), so it must be disclosed as withheld too (PR #5452
    // review).
    let mut mixed_unknown = grouped_first.clone();
    mixed_unknown.id = "probe:pricing:98:predicate".to_string();
    mixed_unknown.probe.location.line = 98;
    mixed_unknown.class = crate::domain::ExposureClass::StaticUnknown;
    let mut snapshot = snapshot_with_selection(Some(applied_selection()?));
    snapshot.findings = vec![
        hidden,
        exposed,
        base_side,
        unknown,
        grouped_first,
        grouped_second,
        mixed_unknown,
    ];
    snapshot.diagnostic_profile = LspDiagnosticProfile::Actionable;
    let harness = handler_harness()?;
    install_snapshot(&harness, snapshot.clone())?;
    let response = call_handler(&harness)?;

    assert_eq!(response["hidden_gap_count"], 2, "{response:#}");
    let listed = response["hidden_gaps"]
        .as_array()
        .ok_or("hidden_gaps is not an array")?
        .iter()
        .map(|gap| gap["finding_id"].as_str().unwrap_or_default().to_string())
        .collect::<Vec<_>>();
    assert!(
        listed.contains(&"probe:pricing:88:predicate".to_string()),
        "{response:#}"
    );
    assert!(
        !listed.iter().any(|id| id.ends_with(":94:predicate")),
        "a static_unknown finding is not a gap: {response:#}"
    );
    assert_eq!(
        listed
            .iter()
            .filter(|id| id.ends_with(":96:predicate") || id.ends_with(":97:predicate"))
            .count(),
        1,
        "one canonical gap is listed once: {response:#}"
    );
    let first = response["hidden_gaps"]
        .as_array()
        .and_then(|gaps| {
            gaps.iter()
                .find(|gap| gap["finding_id"] == "probe:pricing:88:predicate")
        })
        .ok_or("probe 88 missing")?;
    assert_eq!(
        first,
        &serde_json::json!({
            "finding_id": "probe:pricing:88:predicate",
            "file": "src/pricing.rs",
            "line": 88,
            "class": "weakly_exposed",
        })
    );
    // #5276: the withheld static_unknown findings are disclosed in their
    // own additive list with the full-profile escape hatch — still never
    // as a gap, and never as a diagnostic. The withheld set counts group
    // members too: the raw `:94` finding plus the `:98` member of the
    // unpublished canonical group (PR #5452 review).
    assert_eq!(response["withheld_unknown_count"], 2, "{response:#}");
    assert_eq!(
        response["withheld_unknown_truncated"], false,
        "{response:#}"
    );
    // Group order follows the canonical-group key order: the mixed
    // canonical group sorts before the raw finding's own group.
    let withheld_ids: Vec<&str> = response["withheld_unknown_findings"]
        .as_array()
        .ok_or("withheld_unknown_findings is not an array")?
        .iter()
        .map(|item| item["finding_id"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        withheld_ids,
        vec!["probe:pricing:98:predicate", "probe:pricing:94:predicate"],
        "{response:#}"
    );
    assert!(
        response["suppression_disclosure"]
            .as_str()
            .is_some_and(|text| {
                text.contains("withheld") && text.contains("diagnosticProfile")
            }),
        "the listing must name the full-profile escape hatch: {response:#}"
    );

    snapshot.diagnostic_profile = LspDiagnosticProfile::Full;
    let full_harness = handler_harness()?;
    install_snapshot(&full_harness, snapshot)?;
    let full = call_handler(&full_harness)?;
    assert_eq!(full["hidden_gap_count"], 0);
    assert_eq!(full["hidden_gaps"], serde_json::json!([]));
    // The full profile withholds nothing: the disclosure stays silent.
    assert_eq!(full["withheld_unknown_count"], 0);
    assert_eq!(full["withheld_unknown_findings"], serde_json::json!([]));
    assert_eq!(full["suppression_disclosure"], serde_json::Value::Null);
    Ok(())
}

/// #12416: a committed no-scope snapshot must not read as an all-clear
/// through a clean zero-item envelope. The typed outcome rides an
/// additive field (the same Serialize the status payload emits) beside
/// a scope sentence that names the cause and the recovery route — the
/// fact MCP's `empty_scope_hint` carries for the identical state.
#[test]
fn list_actionable_items_discloses_an_empty_scope() -> Result<(), String> {
    let zero_item_selection = zero_item_applied_selection();
    let mut snapshot = snapshot_with_selection(Some(zero_item_selection));
    snapshot.analysis_outcome = Some(no_scope_outcome()?);
    let harness = handler_harness()?;
    install_snapshot(&harness, snapshot)?;
    let response = call_handler(&harness)?;

    // The run did complete: `status` stays `ok`; the disclosure names the
    // scope, it does not downgrade the verdict.
    assert_eq!(response["status"], "ok", "{response:#}");
    assert_eq!(response["total_count"], 0);
    assert_eq!(
        response["analysis_outcome"]["kind"],
        crate::analysis_outcome::AnalysisOutcomeKind::NoScope.as_str(),
        "the typed outcome must ride the response: {response:#}"
    );
    let disclosure = response["scope_disclosure"]
        .as_str()
        .ok_or_else(|| format!("an empty scope must disclose: {response:#}"))?;
    assert!(
        disclosure.contains("not an all-clear"),
        "the sentence must carry the MCP not-all-clear fact: {disclosure}"
    );
    assert!(
        disclosure.contains("default base"),
        "the sentence must name the default-base cause: {disclosure}"
    );
    assert!(
        disclosure.contains("baseRef") && disclosure.contains("ripr.refresh"),
        "the sentence must name the editor recovery route: {disclosure}"
    );
    // The suppression contract ("the profile withheld live findings") is
    // a different fact and stays null on an empty finding set.
    assert_eq!(response["suppression_disclosure"], serde_json::Value::Null);
    Ok(())
}

/// #16992: a saved diff that only deleted files names the deletion and drops
/// the set-a-base route, which cannot help (deleted code has no new side).
/// The list response, the empty-scope marker diagnostic and hover read the
/// same disclosure; a no-scope diff that also held another file section (a
/// submodule bump, an empty added file) keeps the base retry.
#[test]
fn list_actionable_items_names_a_deletion_only_saved_diff() -> Result<(), String> {
    let deletion_outcome = |other_section: bool| -> Result<_, String> {
        let mut outcome = no_scope_outcome()?;
        let mut index = crate::analysis_outcome::ChangedLineIndex::default();
        index.record_deleted("src/old.rs".to_string());
        if other_section {
            index.record_other_file_sections();
        }
        outcome.changed_lines = Some(index);
        Ok(outcome)
    };

    let mut snapshot = snapshot_with_selection(Some(zero_item_applied_selection()));
    snapshot.analysis_outcome = Some(deletion_outcome(false)?);
    let harness = handler_harness()?;
    install_snapshot(&harness, snapshot.clone())?;
    let response = call_handler(&harness)?;
    let disclosure = response["scope_disclosure"]
        .as_str()
        .ok_or_else(|| format!("a deletion-only scope must disclose: {response:#}"))?;
    assert!(
        disclosure.contains("only deleted files") && disclosure.contains("src/old.rs"),
        "the disclosure must name the deletion: {disclosure}"
    );
    assert!(
        disclosure.starts_with("The saved diff"),
        "the LSP names the saved diff, not a committed one: {disclosure}"
    );
    assert!(
        !disclosure.contains("baseRef") && !disclosure.contains("Set the analysis base"),
        "a base retry cannot help a deletion-only diff: {disclosure}"
    );
    assert!(disclosure.contains("not an all-clear"), "{disclosure}");

    let marker = crate::lsp::diagnostics::empty_scope_diagnostic(&snapshot);
    assert!(
        marker.message.contains("only deleted files")
            && !marker.message.contains("Set the analysis base"),
        "{}",
        marker.message
    );
    let recovery = marker
        .data
        .as_ref()
        .and_then(|data| data["recovery"].as_str())
        .unwrap_or_default();
    assert!(!recovery.contains("analysis base"), "{recovery}");

    // Control: another file section beside the deletion keeps the retry.
    let mut snapshot = snapshot_with_selection(Some(zero_item_applied_selection()));
    snapshot.analysis_outcome = Some(deletion_outcome(true)?);
    let harness = handler_harness()?;
    install_snapshot(&harness, snapshot)?;
    let response = call_handler(&harness)?;
    let disclosure = response["scope_disclosure"]
        .as_str()
        .ok_or_else(|| format!("an empty scope must disclose: {response:#}"))?;
    assert!(
        !disclosure.contains("only deleted files") && disclosure.contains("baseRef"),
        "{disclosure}"
    );
    Ok(())
}

/// #20489: when only test evidence changed, the list response, the marker and
/// the hover name the files and the reason the producer recorded, and drop the
/// set-a-base route. The same outcome without that record keeps the route.
#[test]
fn list_actionable_items_names_a_test_only_saved_diff() -> Result<(), String> {
    use crate::analysis::evidence_only::{EvidenceOnlyWording, evidence_only_limitation};
    let wording = EvidenceOnlyWording {
        language: "Rust",
        every_file_is: "is test code",
        files_are: "are test code",
    };
    let outcome = |evidence_only: bool| -> Result<_, String> {
        let limitations = if evidence_only {
            evidence_only_limitation(
                &wording,
                &["tests/t.rs".to_string()],
                &["test: 1".to_string()],
            )?
        } else {
            None
        };
        crate::analysis_outcome::AnalysisOutcome::new(
            crate::analysis_outcome::AnalysisOutcomeKind::NoBehavioralCandidates,
            crate::analysis_outcome::AnalysisIdentity::default(),
            crate::analysis_outcome::AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 1,
                ..Default::default()
            },
            limitations.into_iter().collect(),
        )
    };
    for evidence_only in [true, false] {
        let mut snapshot = snapshot_with_selection(Some(zero_item_applied_selection()));
        snapshot.analysis_outcome = Some(outcome(evidence_only)?);
        let harness = handler_harness()?;
        install_snapshot(&harness, snapshot.clone())?;
        let response = call_handler(&harness)?;
        let disclosure = response["scope_disclosure"]
            .as_str()
            .ok_or_else(|| format!("an empty scope must disclose: {response:#}"))?;
        let marker = crate::lsp::diagnostics::empty_scope_diagnostic(&snapshot);
        let recovery = marker
            .data
            .as_ref()
            .and_then(|data| data["recovery"].as_str())
            .unwrap_or_default();
        for text in [disclosure, marker.message.as_str()] {
            assert_eq!(text.contains("tests/t.rs"), evidence_only, "{text}");
            assert_eq!(text.contains("are test code"), evidence_only, "{text}");
            assert_eq!(text.contains("baseRef"), !evidence_only, "{text}");
        }
        assert!(disclosure.contains("not an all-clear") || !evidence_only);
        assert_eq!(
            recovery.contains("analysis base"),
            !evidence_only,
            "{recovery}"
        );
    }
    Ok(())
}

/// #12416 anti-over-disclosure controls: a complete-clean or
/// finding-bearing snapshot invents no scope sentence, and a
/// no-changed-lines snapshot with a requested base names that base
/// (matching the MCP `Some(base)` arm).
#[test]
fn list_actionable_items_scope_disclosure_controls() -> Result<(), String> {
    let kinds = [
        (
            crate::analysis_outcome::AnalysisOutcomeKind::CompleteNoFindings,
            crate::analysis_outcome::AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 1,
                candidate_line_count: 1,
                probe_count: 1,
                finding_count: 0,
            },
        ),
        (
            crate::analysis_outcome::AnalysisOutcomeKind::CompleteWithFindings,
            crate::analysis_outcome::AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 1,
                candidate_line_count: 1,
                probe_count: 1,
                finding_count: 1,
            },
        ),
    ];
    for (kind, counts) in kinds {
        let mut snapshot = snapshot_with_selection(Some(zero_item_applied_selection()));
        snapshot.analysis_outcome = Some(
            crate::analysis_outcome::AnalysisOutcome::new(
                kind,
                crate::analysis_outcome::AnalysisIdentity::default(),
                counts,
                Vec::new(),
            )
            .map_err(|error| format!("{kind:?} fixture: {error}"))?,
        );
        let harness = handler_harness()?;
        install_snapshot(&harness, snapshot)?;
        let response = call_handler(&harness)?;
        assert_eq!(
            response["scope_disclosure"],
            serde_json::Value::Null,
            "{kind:?} must not disclose a scope: {response:#}"
        );
        assert_eq!(response["analysis_outcome"]["kind"], kind.as_str());
    }

    // A `no_changed_lines` snapshot under a requested base names it.
    let mut snapshot = snapshot_with_selection(Some(zero_item_applied_selection()));
    snapshot.analysis_outcome = Some(
        crate::analysis_outcome::AnalysisOutcome::new(
            crate::analysis_outcome::AnalysisOutcomeKind::NoChangedLines,
            crate::analysis_outcome::AnalysisIdentity::default(),
            crate::analysis_outcome::AnalysisOutcomeCounts::default(),
            Vec::new(),
        )
        .map_err(|error| format!("no_changed_lines fixture: {error}"))?,
    );
    let harness = handler_harness()?;
    harness
        .service
        .inner()
        .set_analysis_config(requested_base_config());
    install_snapshot(&harness, snapshot)?;
    let response = call_handler(&harness)?;
    let disclosure = response["scope_disclosure"]
        .as_str()
        .ok_or_else(|| format!("empty scope must disclose: {response:#}"))?;
    assert!(
        disclosure.contains("origin/main"),
        "a requested base must be named: {disclosure}"
    );
    assert!(
        disclosure.contains("saved diff"),
        "LSP scope disclosure must name saved worktree bytes, not a committed diff: {disclosure}"
    );
    assert!(disclosure.contains("not an all-clear"), "{disclosure}");
    Ok(())
}

/// #5276: the pull channel names profile-withheld `*_unknown` findings
/// with the same escape hatch the status and listing surfaces carry, so
/// a zero-item pull never reads as "no findings" while one is withheld.
#[test]
fn profile_withholding_pull_disclosure_names_the_escape_hatch_only_when_withheld()
-> Result<(), String> {
    let mut unknown = crate::lsp::tests::sample_finding();
    unknown.class = crate::domain::ExposureClass::StaticUnknown;
    let mut snapshot = snapshot_with_selection(Some(applied_selection()?));
    snapshot.findings = vec![unknown];
    snapshot.diagnostic_profile = LspDiagnosticProfile::Actionable;
    let disclosure = super::profile_withholding_pull_disclosure(&snapshot)
        .ok_or("a withheld finding must disclose on the pull channel")?;
    assert!(
        disclosure.contains("1 finding(s)") && !disclosure.contains("static_unknown"),
        "the pull disclosure names the count and the profile: {disclosure}"
    );
    assert!(
        disclosure.contains("diagnosticProfile"),
        "the pull disclosure names the escape hatch: {disclosure}"
    );
    snapshot.diagnostic_profile = LspDiagnosticProfile::Full;
    assert_eq!(
        super::profile_withholding_pull_disclosure(&snapshot),
        None,
        "the full profile withholds nothing"
    );
    snapshot.diagnostic_profile = LspDiagnosticProfile::Actionable;
    snapshot.findings.clear();
    assert_eq!(
        super::profile_withholding_pull_disclosure(&snapshot),
        None,
        "no findings means nothing to disclose"
    );
    Ok(())
}

fn preview_finding(language: crate::domain::LanguageId, file: &str) -> crate::domain::Finding {
    let mut finding = crate::lsp::tests::sample_finding();
    finding.probe.location.file = PathBuf::from(file);
    finding.language = Some(language);
    finding.language_status = Some(crate::domain::LanguageStatus::Preview);
    finding
}

/// #11296: Python and TypeScript preview findings withheld by the
/// actionable profile (no producer-backed fix route) must be disclosed
/// on the pull channel, never silently reading as a clean file. The
/// actionable eligibility predicate stays unchanged: nothing is
/// promoted to a diagnostic here.
#[test]
fn actionable_profile_discloses_withheld_python_and_typescript_preview_findings()
-> Result<(), String> {
    for (language, file) in [
        (crate::domain::LanguageId::Python, "src/click/core.py"),
        (crate::domain::LanguageId::TypeScript, "src/v4/core/util.ts"),
    ] {
        let mut snapshot = snapshot_with_selection(Some(applied_selection()?));
        snapshot.findings = vec![preview_finding(language, file)];
        snapshot.diagnostic_profile = LspDiagnosticProfile::Actionable;

        // Fail-closed: the finding is still not an eligible diagnostic.
        assert_eq!(snapshot.actionable_diagnostic_count(), 0, "{file}");
        let disclosure = super::profile_withholding_pull_disclosure(&snapshot)
            .ok_or_else(|| format!("{file}: withheld preview finding must disclose"))?;
        assert!(
            disclosure.contains("1 preview-language finding(s)")
                && disclosure.contains("diagnosticProfile"),
            "{file}: {disclosure}"
        );
        let summary =
            super::withheld_findings_summary(&snapshot).ok_or("a snapshot yields a summary")?;
        assert_eq!(
            (summary.count, summary.preview, summary.gap),
            (1, 1, 0),
            "{file}"
        );
        assert_eq!(summary.classes, vec!["weakly_exposed"], "{file}");
        let status = super::withheld_findings_status_payload(Some(summary));
        assert_eq!(status["count"], 1, "{status}");
        assert_eq!(status["preview_count"], 1, "{status}");
        assert!(status["recovery_route"].is_string(), "{status}");

        // Negative control: the full profile publishes it instead, so
        // there is nothing withheld to disclose.
        snapshot.diagnostic_profile = LspDiagnosticProfile::Full;
        assert_eq!(super::profile_withholding_pull_disclosure(&snapshot), None);
    }
    Ok(())
}

/// #13636: an `exposed` preview finding is not withheld: there is no gap
/// to repair, so it must not read as a preview finding "not shown in the
/// editor". The same finding as `weakly_exposed` is still disclosed.
#[test]
fn exposed_preview_findings_are_not_disclosed_as_withheld() -> Result<(), String> {
    for (language, file) in [
        (crate::domain::LanguageId::Python, "src/click/core.py"),
        (crate::domain::LanguageId::TypeScript, "src/v4/core/util.ts"),
    ] {
        let mut snapshot = snapshot_with_selection(Some(applied_selection()?));
        let mut finding = preview_finding(language, file);
        finding.class = crate::domain::ExposureClass::Exposed;
        snapshot.findings = vec![finding];
        snapshot.diagnostic_profile = LspDiagnosticProfile::Actionable;
        assert_eq!(super::withheld_preview_summary(&snapshot).0, 0, "{file}");
        let disclosure = super::profile_withholding_pull_disclosure(&snapshot);
        assert!(
            !disclosure
                .as_deref()
                .is_some_and(|text| text.contains("preview-language")),
            "{file}: {disclosure:?}"
        );

        // Discriminator: the same finding as a gap is still disclosed.
        snapshot.findings[0].class = crate::domain::ExposureClass::WeaklyExposed;
        assert_eq!(super::withheld_preview_summary(&snapshot).0, 1, "{file}");
    }
    Ok(())
}

/// #11798: a withheld non-preview (Rust) gap-class finding is counted as
/// a static-gap withholding, never as a preview one, and the pull
/// disclosure names the count, static vocabulary and the `full` route. A
/// finding that is not candidate-current stays silent.
#[test]
fn static_gap_withholding_is_counted_apart_from_preview() -> Result<(), String> {
    let mut snapshot = snapshot_with_selection(Some(applied_selection()?));
    snapshot.diagnostic_profile = LspDiagnosticProfile::Actionable;
    let mut rust = crate::lsp::tests::sample_finding();
    rust.class = crate::domain::ExposureClass::NoStaticPath;
    rust.language_status = None;
    snapshot.findings = vec![rust];
    assert_eq!(super::withheld_preview_summary(&snapshot).0, 0);
    let summary =
        super::withheld_findings_summary(&snapshot).ok_or("a snapshot yields a summary")?;
    assert_eq!((summary.count, summary.preview, summary.gap), (1, 0, 1));
    assert_eq!(summary.classes, vec!["no_static_path"]);
    let disclosure = super::profile_withholding_pull_disclosure(&snapshot)
        .ok_or("a withheld static gap must disclose")?;
    assert!(
        disclosure.contains("1 finding(s) with no static test path found")
            && disclosure.contains("diagnosticProfile"),
        "{disclosure}"
    );
    let status = super::withheld_findings_status_payload(Some(summary));
    assert_eq!(status["count"], 1, "{status}");
    assert_eq!(status["gap_count"], 1, "{status}");
    assert_eq!(status["preview_count"], 0, "{status}");

    // Mixed unknown + static gap keeps both shares named.
    let mut unknown = crate::lsp::tests::sample_finding();
    unknown.id = "probe:unknown".to_string();
    unknown.class = crate::domain::ExposureClass::StaticUnknown;
    snapshot.findings.push(unknown);
    let disclosure = super::profile_withholding_pull_disclosure(&snapshot)
        .ok_or("mixed withholding must disclose")?;
    assert!(
        disclosure.contains("2 finding(s) (1 of the *_unknown classes, 1 with no static"),
        "{disclosure}"
    );

    // Negative controls: full profile withholds nothing.
    snapshot.diagnostic_profile = LspDiagnosticProfile::Full;
    assert_eq!(super::profile_withholding_pull_disclosure(&snapshot), None);
    Ok(())
}

/// Sort a JSON object's keys for a closed-shape comparison.
fn sorted_keys(value: &serde_json::Value) -> Vec<String> {
    let mut keys: Vec<String> = value
        .as_object()
        .map(|object| object.keys().cloned().collect())
        .unwrap_or_default();
    keys.sort();
    keys
}

/// Pin the CURRENT interim response shape of `ripr/listActionableItems`
/// as a closed key set — the same shape recorded in
/// `docs/OUTPUT_SCHEMA.md`. This is the #1603 interim transform, NOT the
/// full `ripr-agent-success.schema.json` envelope reserved for #3009;
/// any field addition or removal is a deliberate wire change that must
/// update the doc and this test together.
#[test]
fn list_actionable_items_interim_response_shape_is_closed() -> Result<(), String> {
    let harness = handler_harness()?;
    install_snapshot(
        &harness,
        snapshot_with_selection(Some(applied_selection()?)),
    )?;
    let response = call_handler(&harness)?;

    assert_eq!(
        sorted_keys(&response),
        vec![
            "allowed_edit_surface",
            // #12416: the typed producer outcome and the empty-scope
            // disclosure joined the interim shape; the doc section and
            // this pin moved together.
            "analysis_outcome",
            "budget_identity",
            "complete_evidence_identity",
            "continuation_or_inspect_route",
            "hidden_gap_count",
            "hidden_gaps",
            "kind",
            "must_not_change",
            "omitted",
            "omitted_count",
            "omitted_truncated",
            "scope_disclosure",
            "seam_evidence_identity",
            "selected",
            "selected_count",
            "snapshot_id",
            "stale",
            "status",
            "suppression_disclosure",
            "total_count",
            "withheld_unknown_count",
            "withheld_unknown_findings",
            "withheld_unknown_truncated",
        ]
    );

    // Error fast paths carry only the closed `error` object; every
    // variant shares the same three-field error shape.
    let expected_error_keys = vec![
        "kind".to_string(),
        "message".to_string(),
        "recovery_route".to_string(),
    ];
    let cases = [(false, "no_snapshot"), (true, "analysis_in_flight")];
    for (install_empty_selection, expected_kind) in cases {
        let empty_harness = handler_harness()?;
        if install_empty_selection {
            install_snapshot(&empty_harness, snapshot_with_selection(None))?;
        }
        let response = call_handler(&empty_harness)?;
        assert_eq!(
            sorted_keys(&response),
            vec!["error".to_string()],
            "top-level shape for {expected_kind}"
        );
        assert_eq!(response["error"]["kind"], expected_kind);
        assert_eq!(
            sorted_keys(&response["error"]),
            expected_error_keys,
            "error shape for {expected_kind}"
        );
    }
    Ok(())
}

/// The #2034 ingress bound runs before any snapshot access or
/// early-return fast path: an over-budget params blob is rejected with a
/// bounded `-32602` even when a fully usable snapshot is installed.
#[test]
fn list_actionable_items_oversized_params_are_rejected_before_handler_work() -> Result<(), String> {
    let harness = handler_harness()?;
    install_snapshot(
        &harness,
        snapshot_with_selection(Some(applied_selection()?)),
    )?;
    let limit = super::super::payload_bounds::MAX_LIST_ACTIONABLE_ITEMS_PARAMS_BYTES;
    let oversized = serde_json::Value::String("x".repeat(limit + 1));
    let result = harness.runtime.block_on(
        harness
            .service
            .inner()
            .ripr_list_actionable_items(oversized),
    );
    let error = result
        .err()
        .ok_or("over-budget params must be rejected with an LSP error")?;
    assert_eq!(
        error.code,
        tower_lsp_server::jsonrpc::ErrorCode::InvalidParams
    );
    assert!(
        error
            .message
            .contains("ripr/listActionableItems params exceed 16384 bytes"),
        "rejection must name the bound, got: {}",
        error.message
    );
    Ok(())
}

/// A finding with a canonical gap, as the snapshot holds it, plus the id
/// its published diagnostic carries in `data.diagnostic_id`.
fn canonical_gap_finding() -> Result<(crate::domain::Finding, String), String> {
    let mut finding = crate::lsp::tests::sample_finding();
    finding.probe.location.file = PathBuf::from("/workspace/src/main.rs");
    finding.canonical_gap = Some(crate::lsp::tests::sample_canonical_gap());
    let diagnostic =
        crate::lsp::diagnostics::diagnostic_for_finding(Path::new("/workspace"), &finding);
    let data = diagnostic
        .data
        .as_ref()
        .ok_or_else(|| "finding diagnostic must carry data".to_string())?;
    let published = data["diagnostic_id"]
        .as_str()
        .ok_or_else(|| format!("diagnostic data must carry diagnostic_id: {data}"))?
        .to_string();
    // Fixture construction: the published id is the canonical gap id, not
    // the finding id, so the gap_id route is what a client copying it uses.
    if published != crate::lsp::tests::sample_canonical_gap().id
        || data["canonical_gap_id"] != serde_json::json!(published)
        || published == finding.id
    {
        return Err(format!(
            "fixture: diagnostic_id must be the canonical gap id: {data}"
        ));
    }
    Ok((finding, published))
}

/// #16984: `ripr.collectContext {gap_id}` accepts the canonical gap id a
/// finding diagnostic publishes as `data.diagnostic_id` and answers with the
/// same packet as the `finding_id` route. Before the fix the gap_id route
/// read only the gap ledger file, which the LSP never writes, so the
/// published id was rejected however often the client refreshed.
#[test]
fn collect_context_gap_id_resolves_the_published_canonical_gap_id() -> Result<(), String> {
    let harness = handler_harness()?;
    let (finding, published) = canonical_gap_finding()?;
    let finding_id = finding.id.clone();
    let mut snapshot = snapshot_with_selection(None);
    snapshot.findings = vec![finding];
    install_snapshot(&harness, snapshot)?;
    let backend = harness.service.inner();

    let by_gap = harness
        .runtime
        .block_on(
            backend
                .commands()
                .collect_context_packet(&[serde_json::json!({ "gap_id": published })]),
        )
        .ok_or_else(|| format!("published canonical gap id {published} must resolve"))?;
    let by_finding = harness
        .runtime
        .block_on(
            backend
                .commands()
                .collect_context_packet(&[serde_json::json!({ "finding_id": finding_id })]),
        )
        .ok_or_else(|| "finding_id route must resolve".to_string())?;
    assert_eq!(
        by_gap, by_finding,
        "the canonical gap id must resolve to its finding's context packet"
    );
    Ok(())
}

/// The canonical-gap-id route resolves only an unambiguous finding, and an
/// explicitly named gap ledger stays the only source for `gap_id`.
#[test]
fn collect_context_gap_id_refuses_ambiguous_ids_and_explicit_ledgers() -> Result<(), String> {
    let harness = handler_harness()?;
    let (finding, published) = canonical_gap_finding()?;
    let mut twin = finding.clone();
    twin.id = "probe:pricing:99:predicate".to_string();
    let backend = harness.service.inner();

    // Positive control on the same snapshot shape: one finding resolves.
    let mut single = snapshot_with_selection(None);
    single.findings = vec![finding.clone()];
    install_snapshot(&harness, single)?;
    if harness
        .runtime
        .block_on(
            backend
                .commands()
                .collect_context_packet(&[serde_json::json!({ "gap_id": published })]),
        )
        .is_none()
    {
        return Err("control: a unique canonical gap id must resolve".to_string());
    }
    let explicit = harness
        .runtime
        .block_on(backend.commands().collect_context_packet(&[
        serde_json::json!({ "gap_id": published, "gap_ledger": "target/ripr/reports/other.json" }),
    ]));
    assert_eq!(
        explicit, None,
        "an explicitly named gap ledger must stay the only gap_id source"
    );

    let mut ambiguous = snapshot_with_selection(None);
    ambiguous.findings = vec![finding, twin];
    install_snapshot(&harness, ambiguous)?;
    let shared = harness.runtime.block_on(
        backend
            .commands()
            .collect_context_packet(&[serde_json::json!({ "gap_id": published })]),
    );
    assert_eq!(
        shared, None,
        "a canonical gap id two findings share must not pick one of them"
    );
    Ok(())
}

/// The unresolved-`gap_id` error names the argument that does resolve
/// instead of a refresh that cannot add the id to a ledger the server never
/// writes (#16984).
#[test]
fn collect_context_unknown_gap_id_error_names_the_finding_id_route() -> Result<(), String> {
    let harness = handler_harness()?;
    install_snapshot(&harness, snapshot_with_selection(None))?;
    let result = harness
        .runtime
        .block_on(harness.service.inner().execute_command(
            tower_lsp_server::ls_types::ExecuteCommandParams {
                command: COLLECT_CONTEXT_COMMAND.to_string(),
                arguments: vec![serde_json::json!({ "gap_id": "gap:rust:absent" })],
                work_done_progress_params: Default::default(),
            },
        ));
    let error = match result {
        Err(error) => error,
        Ok(value) => {
            return Err(format!("unknown gap_id must be an error, got {value:?}"));
        }
    };
    assert_eq!(
        error.code,
        tower_lsp_server::jsonrpc::ErrorCode::InvalidParams
    );
    assert!(
        error
            .message
            .contains("`gap_id` `gap:rust:absent` is not in the gap ledger")
            && error
                .message
                .contains("canonical gap id of exactly one finding")
            && error.message.contains("`finding_id`"),
        "the error must name the resolving route: {}",
        error.message
    );
    assert!(
        !error.message.contains("run `ripr.refresh` and retry"),
        "the error must not offer refresh as the recovery for a present snapshot: {}",
        error.message
    );
    Ok(())
}
