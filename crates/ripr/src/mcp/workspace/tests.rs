#![cfg(not(ripr_lib_test_skip = "mcp"))]
use super::*;
use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcomeCounts, AnalysisRecovery,
    AnalysisRecoveryKind, AnalysisStage,
};
use std::path::PathBuf;

#[test]
fn history_fetch_command_spells_a_canonical_windows_root_as_a_plain_quoted_path() {
    // The drive letter is spliced in so the source holds no local path.
    let drive = 'D';
    let canonical = format!(r"\\?\{drive}:\work\repo shallow");
    assert_eq!(
        history_fetch_command(&canonical, true),
        format!("git -C \"{drive}:/work/repo shallow\" fetch --unshallow")
    );
    // Unix: the root is used as the filesystem spells it, single-quoted.
    assert_eq!(
        history_fetch_command("/srv/repo shallow", false),
        "git -C '/srv/repo shallow' fetch --unshallow"
    );
    // A backslash is a file-name character on Unix and is not rewritten.
    assert_eq!(
        history_fetch_command(r"/srv/odd\name", false),
        r"git -C '/srv/odd\name' fetch --unshallow"
    );
}

#[test]
fn check_retry_recovery_remedy_is_the_tool_not_the_conditional_command() {
    // Real producer: the instructed step is `ripr_refresh`; the `ripr
    // check` command is only the `if the failure persists` fallback.
    let recovery = check_retry_recovery(Path::new("."), Some("main"), RefreshSource::Committed);
    let value = AttemptFailure::new("analysis_failed", "x", recovery).value();
    assert_eq!(value["remedy"]["kind"], "mcp_tool", "{value}");
    assert_eq!(value["remedy"]["tool"], "ripr_refresh", "{value}");
    assert_eq!(value["remedy"]["command"], Value::Null, "{value}");
    assert!(
        value["remedy"]["alternatives"]
            .as_array()
            .is_some_and(|alternatives| alternatives.len() == 1),
        "{value}"
    );
}

fn limitation(kind: AnalysisLimitationKind) -> Result<AnalysisLimitation, String> {
    Ok(AnalysisLimitation::new(
        kind,
        AnalysisStage::DiffParse,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::Retry,
            "inspect the typed limitation before retrying",
        )?,
    ))
}

fn outcome(
    kind: AnalysisOutcomeKind,
    findings: u64,
    limitations: Vec<AnalysisLimitation>,
) -> Result<AnalysisOutcome, String> {
    AnalysisOutcome::new(
        kind,
        Default::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 2,
            candidate_line_count: 2,
            probe_count: 2,
            finding_count: findings,
        },
        limitations,
    )
}

/// A CheckOutput shell carrying only what snapshot binding reads. No
/// analysis runs in these tests: the session contract is exercised
/// against typed producer outcomes directly.
fn output(
    kind: AnalysisOutcomeKind,
    findings: u64,
    limitations: Vec<AnalysisLimitation>,
) -> Result<crate::app::CheckOutput, String> {
    Ok(crate::app::CheckOutput {
        value_origins: Default::default(),
        schema_version: crate::app::CHECK_OUTPUT_SCHEMA_VERSION.to_string(),
        harness_projections: Vec::new(),
        tool: "ripr".to_string(),
        mode: crate::app::Mode::Draft,
        root: PathBuf::from("."),
        base: None,
        analysis_outcome: Some(outcome(kind, findings, limitations)?),
        summary: crate::domain::Summary::default(),
        findings: Vec::new(),
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        outside_root_changes: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    })
}

fn session_with(kind: AnalysisOutcomeKind, findings: u64) -> Result<WorkspaceSession, String> {
    let output = output(kind, findings, Vec::new())?;
    let snapshot = Snapshot::from_output(&output, Some("root:sha256:test"))
        .map_err(|failure| failure.detail)?;
    Ok(WorkspaceSession {
        in_flight: false,
        last_good: Some(Arc::new(snapshot)),
        last_failure: None,
        last_failure_base: None,
        workspace_failure: None,
        repairs: std::collections::BTreeMap::new(),
        superseded_attempts: std::collections::BTreeMap::new(),
        desired_base: None,
        desired_source: RefreshSource::Committed,
        desired_source_defaulted: false,
        superseded_order: std::collections::VecDeque::new(),
        previous_good: None,
    })
}

fn expect_code(result: Result<Value, AttemptFailure>, code: &str) -> Result<(), String> {
    match result {
        Ok(value) => Err(format!("expected {code}, got success: {value}")),
        Err(failure) if failure.code == code => Ok(()),
        Err(failure) => Err(format!("expected {code}, got {}", failure.code)),
    }
}

/// A session whose committed snapshot carries a producer view: rust ran
/// to its boundary with nothing found, python was not selected.
fn session_with_language_view() -> Result<WorkspaceSession, String> {
    use crate::analysis::language_outcome::{
        FixtureDiffResult, LanguageAggregate, LanguageAnalysisOutcomeV1, LanguageCompletenessView,
    };
    let touched = std::collections::BTreeSet::from(["rust".to_string()]);
    let mut aggregate = LanguageAggregate::new("full".to_string());
    for child in LanguageAnalysisOutcomeV1::from_diff_result(
        crate::domain::LanguageId::Rust,
        &FixtureDiffResult {
            changed_files: 1,
            ..FixtureDiffResult::default()
        },
        &[],
        &touched,
        "full",
    ) {
        aggregate.record(child);
    }
    aggregate.record(LanguageAnalysisOutcomeV1::not_selected(
        "python",
        1,
        "language not in the effective [languages].enabled set",
        "full",
    ));
    let view = LanguageCompletenessView::from_aggregate(&aggregate.finish());
    let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
    let mut snapshot = Snapshot::from_output(
        &output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?,
        Some("root:sha256:test"),
    )
    .map_err(|failure| failure.detail)?;
    snapshot.language_view = Some(view);
    session.last_good = Some(Arc::new(snapshot));
    Ok(session)
}

#[test]
fn status_serves_per_language_completeness_from_the_view() -> Result<(), String> {
    let document = session_with_language_view()?.session_document(&SessionProfile::built_in());
    // Literal expectation, independent of the view code under test.
    assert_eq!(
        document["language_completeness"],
        json!([
            { "language": "python", "status": "not_selected" },
            { "language": "rust", "status": "complete_zero" }
        ])
    );
    Ok(())
}

#[test]
fn status_without_a_view_keeps_the_unchanged_shape() -> Result<(), String> {
    for session in [
        WorkspaceSession::default(),
        session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?,
    ] {
        let document = session.session_document(&SessionProfile::built_in());
        assert!(
            document.get("language_completeness").is_none(),
            "{document}"
        );
    }
    Ok(())
}

#[test]
fn every_emitted_session_key_is_declared_by_the_status_schema() -> Result<(), String> {
    let document = session_with_language_view()?.session_document(&SessionProfile::built_in());
    let schema = super::super::protocol::status_success_schema();
    let declared = schema["properties"]["session"]["properties"]
        .as_object()
        .ok_or("session schema must declare properties")?;
    let required = schema["properties"]["session"]["required"]
        .as_array()
        .ok_or("session schema must declare required")?;
    for key in document
        .as_object()
        .ok_or("session must be an object")?
        .keys()
    {
        assert!(declared.contains_key(key), "undeclared session key {key}");
    }
    // The addition is optional: absent from `required`, so a document
    // without it (no snapshot) still satisfies the closed schema.
    assert!(!required.contains(&json!("language_completeness")));
    let item = &declared["language_completeness"]["items"];
    for row in document["language_completeness"]
        .as_array()
        .ok_or("language_completeness must be an array")?
    {
        let status = row["status"].as_str().ok_or("status must be a string")?;
        assert!(
            item["properties"]["status"]["enum"]
                .as_array()
                .ok_or("status enum")?
                .iter()
                .any(|allowed| allowed == status),
            "{status}"
        );
    }
    Ok(())
}

/// #6475: MCP carries no per-language state of its own. What it commits
/// and serves (the typed outcome and its limitations) must agree with
/// the aggregate-owned view on every shared mixed-language fixture.
/// Expectations are literal and independent of the view code.
#[test]
fn committed_snapshot_agrees_with_the_language_completeness_view() -> Result<(), String> {
    use crate::analysis::language_outcome::{DiffCompleteness, LanguageCompletenessView};
    use crate::output::language_view_agreement_tests as shared;
    // (fixture, committed limitation kinds); `None` = refused as unsupported.
    let expected: [(&str, Option<&[&str]>); 9] = [
        ("complete", Some(&[])),
        ("complete_zero", Some(&[])),
        ("partial", Some(&["producer_failure"])),
        ("unavailable", Some(&["language_adapter_unavailable"])),
        ("invalid", Some(&["language_adapter_unavailable"])),
        ("failed", Some(&["producer_failure"])),
        ("unsupported", None),
        (
            "repo_partial_with_not_selected",
            Some(&["language_adapter_unavailable"]),
        ),
        (
            "configured_uncompiled_perl_dual_row",
            Some(&["language_adapter_unavailable"]),
        ),
    ];
    let fixtures = shared::fixtures()?;
    assert_eq!(fixtures.len(), expected.len());
    for (name, kinds) in expected {
        let fixture = fixtures
            .iter()
            .find(|fixture| fixture.name == name)
            .ok_or_else(|| format!("missing fixture {name}"))?;
        let aggregate = shared::aggregate_for(fixture);
        let view = LanguageCompletenessView::from_aggregate(&aggregate);
        let produced = view.total_findings;
        let findings = (0..produced)
            .map(|_| shared::rust_finding())
            .collect::<Result<Vec<_>, _>>()?;
        let outcome = shared::analysis_outcome(fixture, produced as u64)?;
        let output = shared::check_output(findings, view.public_runs.clone(), outcome);
        let committed = Snapshot::from_output(&output, Some("root:sha256:test"));
        match (kinds, committed) {
            (None, Err(failure)) => {
                assert_eq!(failure.code, CODE_UNSUPPORTED_PROFILE, "{name}");
                assert!(
                    failure.detail.contains("language_scope_unsupported"),
                    "{name}: {}",
                    failure.detail
                );
            }
            (Some(kinds), Ok(snapshot)) => {
                let served: Vec<String> = serde_json::to_value(&snapshot.outcome)
                    .map_err(|error| format!("{name}: {error}"))?["limitations"]
                    .as_array()
                    .map(|limitations| {
                        limitations
                            .iter()
                            .filter_map(|item| item["kind"].as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                assert_eq!(served, kinds, "{name}");
                // The view calls a run incomplete exactly when MCP serves
                // a non-complete outcome.
                assert_eq!(
                    view.completeness == DiffCompleteness::Incomplete,
                    !snapshot.outcome.kind.is_complete(),
                    "{name}"
                );
            }
            (None, Ok(_)) => return Err(format!("{name}: unsupported input was committed")),
            (Some(_), Err(failure)) => {
                return Err(format!("{name}: refused: {}", failure.detail));
            }
        }
    }
    Ok(())
}

#[test]
fn complete_zero_and_incomplete_zero_stay_distinct() -> Result<(), String> {
    let complete = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
    let limited = output(
        AnalysisOutcomeKind::PartialWithLimitations,
        0,
        vec![limitation(AnalysisLimitationKind::ProducerFailure)?],
    )?;
    let limited_snapshot = Snapshot::from_output(&limited, Some("root:sha256:test"))
        .map_err(|failure| failure.detail)?;
    let incomplete = WorkspaceSession {
        in_flight: false,
        last_good: Some(Arc::new(limited_snapshot)),
        last_failure: None,
        last_failure_base: None,
        workspace_failure: None,
        repairs: std::collections::BTreeMap::new(),
        superseded_attempts: std::collections::BTreeMap::new(),
        desired_base: None,
        desired_source: RefreshSource::Committed,
        desired_source_defaulted: false,
        superseded_order: std::collections::VecDeque::new(),
        previous_good: None,
    };
    let _ = complete
        .list_gaps(
            None,
            GapListWindow::default(),
            &GapListFilter::default(),
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(|failure| failure.detail)?;
    let incomplete_doc = incomplete
        .list_gaps(
            None,
            GapListWindow::default(),
            &GapListFilter::default(),
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(|failure| failure.detail)?;
    let complete_snapshot = complete
        .last_good
        .as_ref()
        .ok_or_else(|| "complete session lost its snapshot".to_string())?;
    let incomplete_snapshot = incomplete
        .last_good
        .as_ref()
        .ok_or_else(|| "incomplete session lost its snapshot".to_string())?;
    if complete_snapshot.snapshot_id == incomplete_snapshot.snapshot_id {
        return Err(
            "complete-zero and incomplete-zero must not share a snapshot identity".to_string(),
        );
    }
    if complete_snapshot.outcome.kind == incomplete_snapshot.outcome.kind {
        return Err(
            "complete-zero and incomplete-zero must keep distinct outcome kinds".to_string(),
        );
    }
    let incomplete_list = incomplete_doc
        .pointer("/items")
        .and_then(Value::as_array)
        .ok_or_else(|| "incomplete-zero list lost its items array".to_string())?;
    if !incomplete_list.is_empty() {
        return Err("incomplete-zero must not project phantom items".to_string());
    }
    Ok(())
}

#[test]
fn unsupported_input_never_becomes_a_snapshot() -> Result<(), String> {
    let unsupported = output(
        AnalysisOutcomeKind::UnsupportedInput,
        0,
        vec![limitation(AnalysisLimitationKind::CombinedHunkUnsupported)?],
    )?;
    let failure = Snapshot::from_output(&unsupported, None)
        .err()
        .ok_or_else(|| "unsupported input must fail closed".to_string())?;
    if failure.code != CODE_UNSUPPORTED_PROFILE {
        return Err(format!("unexpected failure code: {}", failure.code));
    }
    Ok(())
}

#[test]
fn list_get_snapshot_before_any_refresh_fail_closed() -> Result<(), String> {
    let session = WorkspaceSession::default();
    expect_code(
        session.list_gaps(
            None,
            GapListWindow::default(),
            &GapListFilter::default(),
            crate::mcp::MAX_RESPONSE_BYTES,
        ),
        CODE_NO_SNAPSHOT,
    )?;
    expect_code(session.get_gap("gap:any", None), CODE_NO_SNAPSHOT)?;
    expect_code(
        session.snapshot_document("snapshot:sha256:none"),
        CODE_NO_SNAPSHOT,
    )?;
    let document = session.session_document(&SessionProfile::built_in());
    if document.pointer("/attempt_state").and_then(Value::as_str) != Some("no_snapshot") {
        return Err(format!("fresh session must be no_snapshot: {document}"));
    }
    Ok(())
}

#[test]
fn in_flight_session_reports_analysis_in_flight() -> Result<(), String> {
    let session = WorkspaceSession {
        in_flight: true,
        ..Default::default()
    };
    expect_code(
        session.list_gaps(
            None,
            GapListWindow::default(),
            &GapListFilter::default(),
            crate::mcp::MAX_RESPONSE_BYTES,
        ),
        CODE_ANALYSIS_IN_FLIGHT,
    )?;
    expect_code(session.get_gap("gap:any", None), CODE_ANALYSIS_IN_FLIGHT)?;
    expect_code(
        session.snapshot_document("snapshot:sha256:any"),
        CODE_ANALYSIS_IN_FLIGHT,
    )?;
    let document = session.session_document(&SessionProfile::built_in());
    if document.pointer("/attempt_state").and_then(Value::as_str) != Some("in_flight") {
        return Err(format!("in-flight session state drifted: {document}"));
    }
    Ok(())
}

#[test]
fn stale_snapshot_identity_fails_closed_with_current_identity() -> Result<(), String> {
    let session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
    let current = session
        .last_good
        .as_ref()
        .ok_or_else(|| "missing snapshot".to_string())?
        .snapshot_id
        .clone();
    match session.list_gaps(
        Some("snapshot:sha256:old"),
        GapListWindow::default(),
        &GapListFilter::default(),
        crate::mcp::MAX_RESPONSE_BYTES,
    ) {
        Ok(value) => Err(format!("stale snapshot must fail closed: {value}")),
        Err(failure) if failure.code != CODE_STALE_SNAPSHOT => {
            Err(format!("unexpected failure code: {}", failure.code))
        }
        Err(failure) => {
            if failure
                .data
                .pointer("/current_snapshot_id")
                .and_then(Value::as_str)
                != Some(current.as_str())
            {
                return Err(format!(
                    "stale failure lost the current identity: {}",
                    failure.data
                ));
            }
            Ok(())
        }
    }
}

#[test]
fn a_missing_stale_or_unknown_limitation_read_never_yields_a_limitation_document()
-> Result<(), String> {
    // #11821: the limitation read is committed-facts only. Every state in
    // which the item's limitation cannot be established answers with a
    // typed failure (and its recovery), never with a limitation document a
    // client could read as "no limitation, so a repair route".
    expect_code(
        WorkspaceSession::default().get_limitation("gap:any", None),
        CODE_NO_SNAPSHOT,
    )?;
    expect_code(
        WorkspaceSession {
            in_flight: true,
            ..Default::default()
        }
        .get_limitation("gap:any", None),
        CODE_ANALYSIS_IN_FLIGHT,
    )?;
    let session = session_with_findings(1)?;
    expect_code(
        session.get_limitation("gap:any", Some("snapshot:sha256:old")),
        CODE_STALE_SNAPSHOT,
    )?;
    expect_code(
        session.get_limitation("gap:does-not-exist", None),
        CODE_ITEM_NOT_FOUND,
    )?;
    Ok(())
}

/// A snapshot carrying `count` distinct canonical items, built from the
/// shared gaps test finding with per-index identities. No analysis runs:
/// the session contract is exercised against typed producer output.
fn session_with_findings(count: usize) -> Result<WorkspaceSession, String> {
    session_with_padded_findings(count, 0)
}

/// Like [`session_with_findings`], with `id_pad` filler bytes in every
/// canonical gap identity so omission windows can be byte-bound.
fn session_with_padded_findings(count: usize, id_pad: usize) -> Result<WorkspaceSession, String> {
    let findings = (0..count)
        .map(|index| {
            let mut finding = gaps::test_finding()?;
            finding.id = format!("finding:test:{index}");
            if let Some(gap) = finding.canonical_gap.as_mut() {
                gap.id = format!("gap:test:{index}:{}", "x".repeat(id_pad));
            }
            finding.probe.id = crate::domain::ProbeId(format!("probe:test:{index}"));
            // Distinct files: the shared budget caps items per document,
            // and this fixture needs a workspace-scale selection.
            finding.probe.location =
                crate::domain::SourceLocation::new(format!("src/module{index}.rs"), 12, 5);
            Ok(finding)
        })
        .collect::<Result<Vec<_>, String>>()?;
    let output = crate::app::CheckOutput {
        value_origins: Default::default(),
        schema_version: crate::app::CHECK_OUTPUT_SCHEMA_VERSION.to_string(),
        harness_projections: Vec::new(),
        tool: "ripr".to_string(),
        mode: crate::app::Mode::Draft,
        root: PathBuf::from("."),
        base: None,
        analysis_outcome: Some(outcome(
            AnalysisOutcomeKind::CompleteWithFindings,
            count as u64,
            Vec::new(),
        )?),
        summary: crate::domain::Summary::default(),
        findings,
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        outside_root_changes: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    };
    let snapshot = Snapshot::from_output(&output, Some("root:sha256:test"))
        .map_err(|failure| failure.detail)?;
    Ok(WorkspaceSession {
        in_flight: false,
        last_good: Some(Arc::new(snapshot)),
        last_failure: None,
        last_failure_base: None,
        workspace_failure: None,
        repairs: std::collections::BTreeMap::new(),
        superseded_attempts: std::collections::BTreeMap::new(),
        desired_base: None,
        desired_source: RefreshSource::Committed,
        desired_source_defaulted: false,
        superseded_order: std::collections::VecDeque::new(),
        previous_good: None,
    })
}

/// A session with four deterministically varied canonical items for the
/// #7464 filter proof: distinct files, classes, languages, and
/// commit-time repair readiness. No analysis runs.
fn session_with_varied_findings() -> Result<WorkspaceSession, String> {
    session_with_varied_findings_plus(Vec::new())
}

fn session_with_varied_findings_plus(
    extra: Vec<crate::domain::Finding>,
) -> Result<WorkspaceSession, String> {
    let mut ready = gaps::test_finding()?;
    ready.id = "finding:test:ready".to_string();
    if let Some(gap) = ready.canonical_gap.as_mut() {
        gap.id = "gap:test:ready".to_string();
    }
    ready.probe.id = crate::domain::ProbeId("probe:test:ready".to_string());
    ready.probe.location = crate::domain::SourceLocation::new("src/checkout.rs", 12, 5);

    let mut exposed_python = gaps::test_finding()?;
    exposed_python.id = "finding:test:exposed-python".to_string();
    if let Some(gap) = exposed_python.canonical_gap.as_mut() {
        gap.id = "gap:test:exposed-python".to_string();
    }
    exposed_python.probe.id = crate::domain::ProbeId("probe:test:exposed-python".to_string());
    exposed_python.probe.location = crate::domain::SourceLocation::new("src/cart.py", 7, 1);
    exposed_python.class = crate::domain::ExposureClass::Exposed;
    exposed_python.language = Some(crate::domain::LanguageId::Python);

    let mut unready = gaps::test_finding()?;
    unready.id = "finding:test:unready".to_string();
    unready.canonical_gap = None;
    unready.probe.id = crate::domain::ProbeId("probe:test:unready".to_string());
    unready.probe.location = crate::domain::SourceLocation::new("src/checkout.rs", 30, 1);
    unready.class = crate::domain::ExposureClass::ReachableUnrevealed;

    let mut unlocalized = gaps::test_finding()?;
    unlocalized.id = "finding:test:unlocalized".to_string();
    if let Some(gap) = unlocalized.canonical_gap.as_mut() {
        gap.id = "gap:test:unlocalized".to_string();
    }
    unlocalized.probe.id = crate::domain::ProbeId("probe:test:unlocalized".to_string());
    unlocalized.probe.location = crate::domain::SourceLocation::new("src/limits.rs", 3, 1);
    unlocalized.class = crate::domain::ExposureClass::NoStaticPath;
    unlocalized.language = None;

    let mut findings = vec![ready, exposed_python, unready, unlocalized];
    findings.extend(extra);
    let output = crate::app::CheckOutput {
        value_origins: Default::default(),
        schema_version: crate::app::CHECK_OUTPUT_SCHEMA_VERSION.to_string(),
        harness_projections: Vec::new(),
        tool: "ripr".to_string(),
        mode: crate::app::Mode::Draft,
        root: PathBuf::from("."),
        base: None,
        analysis_outcome: Some(outcome(
            AnalysisOutcomeKind::CompleteWithFindings,
            findings.len() as u64,
            Vec::new(),
        )?),
        summary: crate::domain::Summary::default(),
        findings,
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        outside_root_changes: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    };
    let snapshot = Snapshot::from_output(&output, Some("root:sha256:test"))
        .map_err(|failure| failure.detail)?;
    Ok(WorkspaceSession {
        in_flight: false,
        last_good: Some(Arc::new(snapshot)),
        last_failure: None,
        last_failure_base: None,
        workspace_failure: None,
        repairs: std::collections::BTreeMap::new(),
        superseded_attempts: std::collections::BTreeMap::new(),
        desired_base: None,
        desired_source: RefreshSource::Committed,
        desired_source_defaulted: false,
        superseded_order: std::collections::VecDeque::new(),
        previous_good: None,
    })
}

fn gap_ids(document: &Value) -> Result<Vec<String>, String> {
    document
        .pointer("/items")
        .and_then(Value::as_array)
        .ok_or_else(|| "list lost its items array".to_string())?
        .iter()
        .map(|item| {
            item.pointer("/canonical_id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| "item summary lost its identity".to_string())
        })
        .collect()
}

/// #7464: every list summary projects the commit-time repair-readiness
/// fact, and the projected `repair_packet_ready` bit matches the same
/// item's `ripr_get_gap` readiness block — so agents can sort actionable
/// items without one evidence call per candidate.
#[test]
fn gap_list_summaries_project_readiness_matching_get_gap() -> Result<(), String> {
    let session = session_with_varied_findings()?;
    let document = session
        .list_gaps(
            None,
            GapListWindow::default(),
            &GapListFilter::default(),
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(|failure| failure.detail)?;
    if document.pointer("/selected").and_then(Value::as_u64) != Some(4) {
        return Err(format!("varied fixture must select four items: {document}"));
    }
    let items = document
        .pointer("/items")
        .and_then(Value::as_array)
        .ok_or_else(|| "list lost its items array".to_string())?;
    for item in items {
        let id = item
            .pointer("/canonical_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "item summary lost its identity".to_string())?;
        let summary_ready = item
            .pointer("/repair_packet_ready")
            .and_then(Value::as_bool)
            .ok_or_else(|| format!("summary {id} lost its readiness projection"))?;
        let ineligibility = item
            .get("repair_ineligibility")
            .ok_or_else(|| format!("summary {id} lost its ineligibility projection"))?;
        if summary_ready != ineligibility.is_null() {
            return Err(format!(
                "summary {id} must carry a null ineligibility exactly when ready: {item}"
            ));
        }
        let gap = session
            .get_gap(id, None)
            .map_err(|failure| failure.detail)?;
        let gap_ready = gap
            .pointer("/item/readiness/repair_packet_ready")
            .and_then(Value::as_bool)
            .ok_or_else(|| format!("gap {id} lost its readiness block"))?;
        if summary_ready != gap_ready {
            return Err(format!(
                "summary readiness ({summary_ready}) must match get_gap ({gap_ready}) for {id}"
            ));
        }
    }
    let by_id = |id: &str| {
        items
            .iter()
            .find(|item| item.pointer("/canonical_id").and_then(Value::as_str) == Some(id))
            .ok_or_else(|| format!("missing summary {id}"))
    };
    if by_id("gap:test:ready")?.pointer("/repair_packet_ready") != Some(&Value::Bool(true))
        || by_id("gap:test:ready")?.get("repair_ineligibility") != Some(&Value::Null)
    {
        return Err(
            "the established finding must project ready with null ineligibility".to_string(),
        );
    }
    if by_id("finding:test:unready")?.pointer("/repair_packet_ready") != Some(&Value::Bool(false))
        || by_id("finding:test:unready")?
            .pointer("/repair_ineligibility")
            .and_then(Value::as_str)
            != Some("discriminator_not_populated_for_language")
    {
        return Err(format!(
            "the gapless finding must project the typed refusal: {}",
            by_id("finding:test:unready")?
        ));
    }
    Ok(())
}

/// #9604 batch G finding 29: a gap list over a partial run must disclose
/// the run's outcome, not read as clean. The block embeds the snapshot's
/// typed outcome kind, a plain label, and the limitation kinds — and stays
/// consistent with the snapshot resource.
#[test]
fn gap_list_discloses_the_snapshots_analysis_outcome() -> Result<(), String> {
    let session = session_with_varied_findings()?;
    let document = session
        .list_gaps(
            None,
            GapListWindow::default(),
            &GapListFilter::default(),
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(|failure| failure.detail)?;
    let snapshot_id = document
        .pointer("/snapshot_id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("gap list lost its snapshot identity: {document}"))?
        .to_string();
    let snapshot = session
        .snapshot_document(&snapshot_id)
        .map_err(|failure| failure.detail)?;
    let snapshot_kind = snapshot
        .pointer("/outcome/kind")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("snapshot resource lost its outcome kind: {snapshot}"))?;
    let list_kind = document
        .pointer("/outcome/kind")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("gap list omitted the run outcome: {document}"))?;
    if list_kind != snapshot_kind {
        return Err(format!(
            "gap list outcome ({list_kind}) must match the snapshot resource ({snapshot_kind})"
        ));
    }
    if document
        .pointer("/outcome/label")
        .and_then(Value::as_str)
        .is_none()
    {
        return Err(format!("gap list outcome lost its plain label: {document}"));
    }
    let outcome_limitations = document
        .pointer("/outcome/limitations")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("gap list outcome lost its limitations array: {document}"))?;
    let snapshot_limitations = snapshot
        .pointer("/outcome/limitations")
        .and_then(Value::as_array)
        .map(|limitations| limitations.len())
        .unwrap_or(0);
    if outcome_limitations.len() != snapshot_limitations {
        return Err(format!(
            "gap list carried {} outcome limitations where the snapshot carries {snapshot_limitations}",
            outcome_limitations.len()
        ));
    }
    Ok(())
}

/// #13280: a zero-item snapshot that examined no behavior says
/// `not_analyzed` and not clean in the gap list too, whatever its source;
/// complete-clean and nonempty-but-filtered-to-zero lists never do. The
/// fields describe the outcome kind, not the capture source: the
/// committed-specific explanation stays in `empty_scope_hint`, which a
/// worktree snapshot still never carries (#13096 worktree leg).
#[test]
fn gap_list_says_not_analyzed_for_an_empty_scope_snapshot() -> Result<(), String> {
    let list = |session: &WorkspaceSession, filter: &GapListFilter| {
        session
            .list_gaps(
                None,
                GapListWindow::default(),
                filter,
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)
    };
    for kind in [
        AnalysisOutcomeKind::NoScope,
        AnalysisOutcomeKind::NoChangedLines,
        AnalysisOutcomeKind::NoBehavioralCandidates,
    ] {
        let counts = if kind == AnalysisOutcomeKind::NoBehavioralCandidates {
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 2,
                ..Default::default()
            }
        } else {
            AnalysisOutcomeCounts::default()
        };
        let mut empty = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
        empty.analysis_outcome = Some(AnalysisOutcome::new(
            kind,
            Default::default(),
            counts,
            Vec::new(),
        )?);
        let snapshot = Snapshot::from_output(&empty, Some("root:sha256:test"))
            .map_err(|failure| failure.detail)?;
        let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        session.last_good = Some(Arc::new(snapshot));
        let document = list(&session, &GapListFilter::default())?;
        assert_eq!(document["total"], json!(0), "{kind:?}: {document}");
        assert_eq!(
            document["outcome"]["kind"],
            json!(kind.as_str()),
            "{document}"
        );
        assert_eq!(
            document["outcome"]["analysis_status"],
            json!("not_analyzed"),
            "{kind:?} list must say not_analyzed: {document}"
        );
        assert_eq!(document["outcome"]["clean"], json!(false), "{document}");
        // #13096 worktree leg: the same zero-item snapshot from a
        // worktree source examined no saved behavior either, so the
        // source-neutral fields apply to it as well. Only the
        // committed-specific `empty_scope_hint` stays withheld (pinned
        // in the refresh test below).
        let mut worktree = Snapshot::from_output(&empty, Some("root:sha256:test"))
            .map_err(|failure| failure.detail)?;
        worktree.source = RefreshSource::Worktree;
        session.last_good = Some(Arc::new(worktree));
        let document = list(&session, &GapListFilter::default())?;
        assert_eq!(
            document["outcome"]["analysis_status"],
            json!("not_analyzed"),
            "{kind:?} worktree list must say not_analyzed: {document}"
        );
        assert_eq!(document["outcome"]["clean"], json!(false), "{document}");
    }
    // Control: a complete-clean zero-item snapshot is a decision, not an
    // unexamined scope.
    let session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
    let document = list(&session, &GapListFilter::default())?;
    assert!(
        document["outcome"].get("analysis_status").is_none()
            && document["outcome"].get("clean").is_none(),
        "complete-clean must not say not_analyzed: {document}"
    );
    Ok(())
}

/// #9604 batch G finding 34: ignored-file disclosure must name the
/// languages the snapshot actually analyzed, not hardcode Rust.
#[test]
fn analyzed_language_label_follows_the_committed_findings() -> Result<(), String> {
    let rust_only = vec![gaps::test_finding()?];
    assert_eq!(analyzed_language_label(&rust_only), "Rust");
    let mut python = gaps::test_finding()?;
    python.language = Some(crate::domain::LanguageId::Python);
    assert_eq!(analyzed_language_label(&[python]), "Python");
    let mut typescript = gaps::test_finding()?;
    typescript.language = Some(crate::domain::LanguageId::TypeScript);
    let mixed = vec![rust_only[0].clone(), typescript];
    assert_eq!(analyzed_language_label(&mixed), "mixed-language");
    let no_language: Vec<crate::domain::Finding> = Vec::new();
    assert_eq!(analyzed_language_label(&no_language), "source");
    Ok(())
}
/// Closed gap: when every selected item is an already-gripped `exposed`
/// item the empty default list says "no test gap found", not "findings
/// below"; one open (non-exposed) item keeps the original label.
#[test]
fn closed_gap_list_label_says_no_test_gap_found() -> Result<(), String> {
    let list_with = |all_exposed: bool,
                     budget_omission: bool,
                     ineligibility: &'static str,
                     withheld: bool,
                     filter: GapListFilter|
     -> Result<Value, String> {
        let mut session = session_with_findings(2)?;
        let snapshot = session
            .last_good
            .as_mut()
            .and_then(Arc::get_mut)
            .ok_or("fixture snapshot must be uniquely owned")?;
        for (index, item) in snapshot.items.iter_mut().enumerate() {
            if all_exposed || index == 0 {
                item.class = crate::domain::ExposureClass::Exposed.as_str().to_string();
                item.repair_readiness.ineligibility = Some(ineligibility);
            }
        }
        if budget_omission {
            snapshot
                .selection
                .omitted
                .push(crate::lsp::diagnostic_budget::OmittedDiagnosticItem {
                    canonical_id: "gap:test:budget-omitted".to_string(),
                    reason:
                        crate::lsp::diagnostic_budget::OmittedDiagnosticReason::DocumentItemLimit,
                });
        }
        if withheld {
            snapshot.withheld.push(WithheldItem {
                canonical_id: "gap:test:owner-opted-out".to_string(),
                finding_id: "finding:test:owner-opted-out".to_string(),
                owner: Some("skipped_owner".to_string()),
            });
        }
        session
            .list_gaps(
                None,
                GapListWindow::default(),
                &filter,
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)
    };
    let list = |all_exposed: bool, budget_omission: bool, filter: GapListFilter| {
        list_with(
            all_exposed,
            budget_omission,
            crate::mcp::repair_admission::SEAM_ALREADY_GRIPPED,
            false,
            filter,
        )
    };
    let closed = list(true, false, GapListFilter::default())?;
    assert_eq!(closed["items"], json!([]), "{closed}");
    assert_eq!(closed["exposed_omitted"], json!(2), "{closed}");
    assert!(
        closed["outcome"]["label"]
            .as_str()
            .is_some_and(|label| label.starts_with("no test gap found")),
        "{closed}"
    );
    let keeps_label = |document: &Value| document["outcome"]["label"] == json!("findings below");
    // Negative control: one open item keeps the typed outcome's label.
    let open = list(false, false, GapListFilter::default())?;
    assert_eq!(open["exposed_omitted"], json!(1), "{open}");
    assert!(keeps_label(&open), "{open}");
    // Exposed but refused for another cause: listed as open, never closed.
    let truncated = list_with(
        true,
        false,
        crate::mcp::repair_admission::SEAM_INVENTORY_TRUNCATED,
        false,
        GapListFilter::default(),
    )?;
    assert!(keeps_label(&truncated), "{truncated}");
    assert_eq!(
        truncated["items"].as_array().map(Vec::len),
        Some(2),
        "{truncated}"
    );
    // Budget-omitted items are unseen and may be open: never an all-clear.
    let overflow = list(true, true, GapListFilter::default())?;
    assert_eq!(overflow["exposed_omitted"], json!(2), "{overflow}");
    assert!(keeps_label(&overflow), "{overflow}");
    // An owner opt-out withholds a finding the list never serves: every
    // served item closed is still not an all-clear, and the disclosure stays.
    let opted_out = list_with(
        true,
        false,
        crate::mcp::repair_admission::SEAM_ALREADY_GRIPPED,
        true,
        GapListFilter::default(),
    )?;
    assert_eq!(opted_out["items"], json!([]), "{opted_out}");
    assert_eq!(opted_out["exposed_omitted"], json!(2), "{opted_out}");
    assert!(keeps_label(&opted_out), "{opted_out}");
    assert!(
        opted_out.to_string().contains("\"withheld\":1"),
        "owner opt-out disclosure must stay: {opted_out}"
    );
    // A narrowed list says nothing about the rest of the snapshot.
    let by_file = list(
        true,
        false,
        GapListFilter {
            file: Some("src/module0.rs".to_string()),
            ..Default::default()
        },
    )?;
    assert_eq!(by_file["exposed_omitted"], json!(1), "{by_file}");
    assert!(keeps_label(&by_file), "{by_file}");
    let by_language = list(
        true,
        false,
        GapListFilter {
            language: Some("rust".to_string()),
            ..Default::default()
        },
    )?;
    assert!(
        by_language["exposed_omitted"]
            .as_u64()
            .is_some_and(|n| n > 0),
        "{by_language}"
    );
    assert!(keeps_label(&by_language), "{by_language}");
    // An explicit class lists the exposed items and omits none.
    let by_class = list(
        true,
        false,
        GapListFilter {
            class: Some("exposed".to_string()),
            ..Default::default()
        },
    )?;
    assert!(keeps_label(&by_class), "{by_class}");
    let by_ready = list(
        true,
        false,
        GapListFilter {
            repair_ready: Some(true),
            ..Default::default()
        },
    )?;
    assert!(
        by_ready["exposed_omitted"].as_u64().is_some_and(|n| n > 0),
        "{by_ready}"
    );
    assert!(keeps_label(&by_ready), "{by_ready}");
    Ok(())
}

/// #14327: with no `class` filter the list leaves out `exposed` items the
/// shared seam gate refused as `seam_already_gripped` and discloses them as
/// `exposed_omitted`. An `exposed` item refused for limited evidence (a
/// truncated seam inventory) and a repair-ready `exposed` item stay listed;
/// an explicit class lists them all, and whole-snapshot counts do not
/// shrink.
#[test]
fn default_gap_list_omits_exposed_and_discloses_the_count() -> Result<(), String> {
    let exposed_unready = |name: &str, line: usize| -> Result<crate::domain::Finding, String> {
        let mut finding = gaps::test_finding()?;
        finding.id = format!("finding:test:exposed-{name}");
        finding.canonical_gap = None;
        finding.probe.id = crate::domain::ProbeId(format!("probe:test:exposed-{name}"));
        finding.probe.location = crate::domain::SourceLocation::new("src/checkout.rs", line, 1);
        finding.class = crate::domain::ExposureClass::Exposed;
        Ok(finding)
    };
    let mut session = session_with_varied_findings_plus(vec![
        exposed_unready("gripped", 40)?,
        exposed_unready("truncated", 50)?,
    ])?;
    // Bind the shared seam gate's verdicts the way commit does
    // (`RepairReadiness::with_seam_verdict`): no analysis runs here.
    let snapshot = session
        .last_good
        .as_mut()
        .and_then(Arc::get_mut)
        .ok_or("fixture snapshot must be uniquely owned")?;
    for (id, code) in [
        (
            "finding:test:exposed-gripped",
            crate::mcp::repair_admission::SEAM_ALREADY_GRIPPED,
        ),
        (
            "finding:test:exposed-truncated",
            crate::mcp::repair_admission::SEAM_INVENTORY_TRUNCATED,
        ),
    ] {
        let item = snapshot
            .items
            .iter_mut()
            .find(|item| item.finding_id == id)
            .ok_or_else(|| format!("fixture lost {id}"))?;
        assert!(!item.repair_ready(), "precondition: {id} starts unready");
        item.repair_readiness.ineligibility = Some(code);
    }
    let list = |filter: &GapListFilter| {
        session
            .list_gaps(
                None,
                GapListWindow::default(),
                filter,
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)
    };
    let default = list(&GapListFilter::default())?;
    let mut ids = gap_ids(&default)?;
    ids.sort();
    assert_eq!(
        ids,
        vec![
            "finding:test:exposed-truncated".to_string(),
            "finding:test:unready".to_string(),
            "gap:test:exposed-python".to_string(),
            "gap:test:ready".to_string(),
            "gap:test:unlocalized".to_string(),
        ],
        "{default}"
    );
    assert_eq!(default["exposed_omitted"], json!(1), "{default}");
    assert!(
        default["exposed_route"]
            .as_str()
            .is_some_and(|route| route.contains("class: \"exposed\"")),
        "{default}"
    );
    assert_eq!(default["filtered"], json!(5), "{default}");
    assert_eq!(default["selected"], json!(6), "{default}");
    assert_eq!(default["total"], json!(6), "{default}");
    assert_eq!(default["page"]["returned"], json!(5), "{default}");
    assert_eq!(default["filters"]["class"], Value::Null, "{default}");

    let exposed = list(&GapListFilter {
        class: Some("exposed".to_string()),
        ..Default::default()
    })?;
    let mut ids = gap_ids(&exposed)?;
    ids.sort();
    assert_eq!(
        ids,
        vec![
            "finding:test:exposed-gripped".to_string(),
            "finding:test:exposed-truncated".to_string(),
            "gap:test:exposed-python".to_string(),
        ],
        "{exposed}"
    );
    assert!(exposed.get("exposed_omitted").is_none(), "{exposed}");
    assert!(exposed.get("exposed_route").is_none(), "{exposed}");
    assert_eq!(exposed["filtered"], json!(3), "{exposed}");

    // Another explicit class neither lists nor counts exposed items.
    let weak = list(&GapListFilter {
        class: Some("weakly_exposed".to_string()),
        ..Default::default()
    })?;
    assert!(weak.get("exposed_omitted").is_none(), "{weak}");

    // The count follows the other dimensions: this file holds the one
    // gripped exposed item, so a file-narrowed default still discloses it.
    let narrowed = list(&GapListFilter {
        file: Some("src/limits.rs".to_string()),
        ..Default::default()
    })?;
    assert!(narrowed.get("exposed_omitted").is_none(), "{narrowed}");
    let checkout = list(&GapListFilter {
        file: Some("src/checkout.rs".to_string()),
        ..Default::default()
    })?;
    assert_eq!(checkout["exposed_omitted"], json!(1), "{checkout}");
    assert_eq!(checkout["filtered"], json!(3), "{checkout}");
    Ok(())
}

/// dimensions combine conjunctively, and `offset`/`limit` page the
/// narrowed set — while `selected` stays the full stored-selection count
/// and `filters` echoes the request.
#[test]
fn gap_list_filters_narrow_each_dimension_then_combine_before_paging() -> Result<(), String> {
    let session = session_with_varied_findings()?;
    let filtered = |filter: &GapListFilter| {
        session
            .list_gaps(
                None,
                GapListWindow::default(),
                filter,
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)
    };
    let file = |value: &str| GapListFilter {
        file: Some(value.to_string()),
        ..Default::default()
    };
    let class = |value: &str| GapListFilter {
        class: Some(value.to_string()),
        ..Default::default()
    };
    let language = |value: &str| GapListFilter {
        language: Some(value.to_string()),
        ..Default::default()
    };
    let ready = |value: bool| GapListFilter {
        repair_ready: Some(value),
        ..Default::default()
    };

    // One dimension at a time.
    let cases: &[(&str, GapListFilter, &[&str])] = &[
        ("class", class("exposed"), &["gap:test:exposed-python"]),
        ("language", language("python"), &["gap:test:exposed-python"]),
        (
            "language rust",
            language("rust"),
            &["gap:test:ready", "finding:test:unready"],
        ),
        (
            "file exact",
            file("./src/checkout.rs"),
            &["gap:test:ready", "finding:test:unready"],
        ),
        (
            "file bare",
            file("src/checkout.rs"),
            &["gap:test:ready", "finding:test:unready"],
        ),
        (
            "file basename",
            file("checkout.rs"),
            &["gap:test:ready", "finding:test:unready"],
        ),
        (
            "file prefix",
            file("src/"),
            &[
                "gap:test:ready",
                "gap:test:exposed-python",
                "finding:test:unready",
                "gap:test:unlocalized",
            ],
        ),
        (
            "ready true",
            ready(true),
            &[
                "gap:test:ready",
                "gap:test:exposed-python",
                "gap:test:unlocalized",
            ],
        ),
        ("ready false", ready(false), &["finding:test:unready"]),
    ];
    for (name, filter, expected) in cases {
        let document = filtered(filter)?;
        let mut ids = gap_ids(&document)?;
        ids.sort();
        let mut expected = expected.to_vec();
        expected.sort();
        if ids != expected {
            return Err(format!("{name} narrowed to {ids:?}, expected {expected:?}"));
        }
        if document.pointer("/filtered").and_then(Value::as_u64) != Some(expected.len() as u64) {
            return Err(format!("{name} lost its filtered count: {document}"));
        }
        if document.pointer("/selected").and_then(Value::as_u64) != Some(4) {
            return Err(format!(
                "{name} must not rewrite the stored-selection count: {document}"
            ));
        }
    }

    // `selected` stays the budget count while `filtered` counts the
    // narrowed set, and the request is echoed for audit.
    let document = filtered(&file("src/checkout.rs"))?;
    if document.pointer("/filters/file").and_then(Value::as_str) != Some("src/checkout.rs")
        || document.pointer("/filters/class") != Some(&Value::Null)
        || document.pointer("/filters/language") != Some(&Value::Null)
        || document.pointer("/filters/repair_ready") != Some(&Value::Null)
    {
        return Err(format!("narrowed list must echo its filters: {document}"));
    }

    // Dimensions combine conjunctively.
    let combined = filtered(&GapListFilter {
        file: Some("src/checkout.rs".to_string()),
        repair_ready: Some(false),
        ..Default::default()
    })?;
    if gap_ids(&combined)? != vec!["finding:test:unready".to_string()] {
        return Err(format!("combined filters must conjoin: {combined}"));
    }
    let combined = filtered(&GapListFilter {
        class: Some("weakly_exposed".to_string()),
        repair_ready: Some(true),
        ..Default::default()
    })?;
    if gap_ids(&combined)? != vec!["gap:test:ready".to_string()] {
        return Err(format!("combined filters must conjoin: {combined}"));
    }

    // An unknown value narrows to an empty disclosed page, not an error.
    let empty = filtered(&class("bogus"))?;
    if !gap_ids(&empty)?.is_empty()
        || empty.pointer("/filtered").and_then(Value::as_u64) != Some(0)
        || empty.pointer("/page/returned").and_then(Value::as_u64) != Some(0)
        || empty.pointer("/page/has_more").and_then(Value::as_bool) != Some(false)
        || empty.pointer("/selected").and_then(Value::as_u64) != Some(4)
    {
        return Err(format!(
            "unknown filter value must be an empty disclosed page: {empty}"
        ));
    }

    // Filter-then-page: the window walks the narrowed set, and the bound
    // continuation resumes narrowed.
    let first = session
        .list_gaps(
            None,
            GapListWindow {
                offset: 0,
                limit: Some(1),
                ..GapListWindow::default()
            },
            &file("src/checkout.rs"),
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(|failure| failure.detail)?;
    if first.pointer("/page/returned").and_then(Value::as_u64) != Some(1)
        || first.pointer("/page/has_more").and_then(Value::as_bool) != Some(true)
        || first.pointer("/page/next_offset").and_then(Value::as_u64) != Some(1)
        || first.pointer("/filtered").and_then(Value::as_u64) != Some(2)
    {
        return Err(format!(
            "first narrowed page must disclose its window: {first}"
        ));
    }
    if first
        .pointer("/continuation/next_page/arguments/file")
        .and_then(Value::as_str)
        != Some("src/checkout.rs")
        || first
            .pointer("/continuation/next_page/arguments/offset")
            .and_then(Value::as_u64)
            != Some(1)
        || first
            .pointer("/continuation/next_page/arguments/limit")
            .and_then(Value::as_u64)
            != Some(1)
    {
        return Err(format!(
            "the bound continuation must pin the narrowed walk: {first}"
        ));
    }
    let second = session
        .list_gaps(
            None,
            GapListWindow {
                offset: 1,
                limit: Some(1),
                ..GapListWindow::default()
            },
            &file("src/checkout.rs"),
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(|failure| failure.detail)?;
    if second.pointer("/page/has_more").and_then(Value::as_bool) != Some(false) {
        return Err(format!("second narrowed page must terminate: {second}"));
    }
    let mut walked = gap_ids(&first)?;
    walked.extend(gap_ids(&second)?);
    walked.sort();
    if walked
        != vec![
            "finding:test:unready".to_string(),
            "gap:test:ready".to_string(),
        ]
    {
        return Err(format!(
            "paged walk must cover the narrowed set once: {walked:?}"
        ));
    }
    Ok(())
}

/// #7464: the file matcher accepts exact, prefix, and trailing-segment
/// spellings across the `./` boundary, and refuses partial-segment
/// prefixes and empty filters.
#[test]
fn gap_file_filter_matching_is_segment_bounded() {
    for filter in [
        "./src/checkout.rs",
        "src/checkout.rs",
        "checkout.rs",
        "./src",
        "src",
        "src/",
    ] {
        assert!(
            gap_file_matches("./src/checkout.rs", filter),
            "{filter} must match ./src/checkout.rs"
        );
    }
    for filter in [
        "src/check",
        "src/checkout",
        "checkout.r",
        "src/other.rs",
        "src/checkout.rs/",
        "",
    ] {
        assert!(
            !gap_file_matches("./src/checkout.rs", filter),
            "{filter} must not match ./src/checkout.rs"
        );
    }
    assert!(!gap_file_matches("./src/checkout.rs", "./src/checkout.rs/"));
}

/// The shared recovery owner emits a bounded failure without cutting an
/// executable command, even for a pathological captured root spelling.
#[test]
fn oversized_gap_item_recovery_leaves_mcp() -> Result<(), String> {
    let mut output = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
    output.root = PathBuf::from("captured repository with spaces");
    output.base = Some("nondefault-base".to_string());
    let recovery = gap_item_recovery(&output, RefreshSource::Worktree);
    let document = json!({"evidence": "x".repeat(crate::mcp::MAX_RESPONSE_BYTES)});
    let Err(failure) = bounded_document(document, &recovery) else {
        return Err("an oversized gap item was accepted".to_string());
    };
    assert_eq!(failure.code, CODE_RESULT_TOO_LARGE);
    assert!(failure.recovery.contains("--worktree --json"));
    assert!(
        failure
            .recovery
            .contains("related tests are capped per finding")
    );
    assert!(!failure.recovery.contains("one item through ripr_get_gap"));
    output.root = PathBuf::from("\"\\".repeat(MAX_FAILURE_RECOVERY_BYTES));
    let long = gap_item_recovery(&output, RefreshSource::Worktree);
    assert_eq!(long, RECOVERY_TOO_LONG);
    assert!(!long.contains("ripr check"));
    assert!(long.len() <= MAX_FAILURE_RECOVERY_BYTES);
    Ok(())
}

#[test]
fn generic_check_failure_recovery_binds_requested_root_base_and_source() -> Result<(), String> {
    // An existing root: a vanished one takes the restart recovery instead.
    let root = std::env::temp_dir().join("captured failure root");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    for source in [RefreshSource::Committed, RefreshSource::Worktree] {
        let failure = check_failure(
            &crate::core_error::CoreError::message("an untyped diagnostic"),
            &root,
            Some("captured-base"),
            source,
        );
        assert!(failure.recovery.contains("captured failure root"));
        assert!(failure.recovery.contains("--root "));
        assert!(failure.recovery.contains("captured-base"));
        assert!(failure.recovery.contains("--base "));
        let (expected, wrong) = match source {
            RefreshSource::Committed => ("--committed --json", "--worktree"),
            RefreshSource::Worktree => ("--worktree --json", "--committed"),
        };
        assert!(failure.recovery.contains(expected), "{}", failure.recovery);
        assert!(!failure.recovery.contains(wrong), "{}", failure.recovery);
        let begin = failure
            .recovery
            .find('{')
            .ok_or_else(|| format!("missing JSON retry: {}", failure.recovery))?;
        let end = failure.recovery[begin..]
            .find('}')
            .map(|end| begin + end + 1);
        let end = end.ok_or_else(|| format!("unfinished JSON retry: {}", failure.recovery))?;
        let arguments: Value = serde_json::from_str(&failure.recovery[begin..end])
            .map_err(|error| format!("invalid retry JSON: {error}"))?;
        assert_eq!(arguments["base"], "captured-base");
        // #13096: the retry always names its source, because an omitted
        // source follows the tree's current state.
        assert_eq!(arguments["source"], source.as_str());
    }
    Ok(())
}

/// #15105: the shared authority's base repairs are worded for the CLI
/// (`--base trunk`, `--base HEAD --worktree`). The MCP detail keeps that
/// wording and says once, ahead of it, which tool argument carries the
/// flag; a detail that names no flag is left alone.
#[test]
fn check_failure_detail_maps_a_cli_base_flag_to_the_tool_argument() {
    use crate::core_error::CoreError;
    let root = std::env::temp_dir().join("flag note root");
    let shared = "could not resolve a default base. Other branches here: `trunk`; for example `--base trunk`.";
    for error in [
        CoreError::base_unresolvable(shared),
        CoreError::message(format!("wrapped: {shared}")),
    ] {
        let failure = check_failure(&error, &root, None, RefreshSource::Committed);
        assert!(
            failure.detail.ends_with("for example `--base trunk`."),
            "{}",
            failure.detail
        );
        assert!(
            failure.detail.starts_with(&format!(
                "shared check authority failed ({CLI_BASE_FLAG_NOTE}): "
            )),
            "{}",
            failure.detail
        );
        assert_eq!(failure.detail.matches(CLI_BASE_FLAG_NOTE).count(), 1);
    }
    assert!(CLI_BASE_FLAG_NOTE.contains("ripr_refresh's `base` argument"));
    assert!(CLI_BASE_FLAG_NOTE.contains(r#"`--worktree` is `source: "worktree"`"#));
    let plain = check_failure(
        &CoreError::base_unresolvable("the base does not resolve"),
        &root,
        Some("gone"),
        RefreshSource::Committed,
    );
    assert_eq!(
        plain.detail,
        "shared check authority failed: the base does not resolve"
    );
}

/// #21582: an attempt that finished after its root was deleted is refused
/// with the restart route; over a root that is still there it keeps its
/// result, and a failure keeps the #20434 rule.
#[test]
fn a_finished_attempt_over_a_deleted_root_is_refused() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-settle-root-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".git")).map_err(|error| error.to_string())?;
    let retry =
        || AttemptFailure::new(CODE_ANALYSIS_FAILED, "a stage failed", "retry ripr_refresh");
    let had = root_git_entry(&dir);
    assert!(had);
    assert_eq!(
        settle_against_root(&dir, had, Ok(7)).map_err(|f| f.detail),
        Ok(7)
    );
    let kept = settle_against_root::<u8>(&dir, had, Err(retry())).err();
    assert_eq!(
        kept.map(|f| f.recovery),
        Some("retry ripr_refresh".to_string())
    );

    // Deleted and recreated empty, as a late cache write leaves it: the
    // directory is there, the repository is not.
    std::fs::remove_dir_all(&dir).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(dir.join("target")).map_err(|error| error.to_string())?;
    let recreated = settle_against_root(&dir, had, Ok(7))
        .err()
        .ok_or("a recreated empty root must fail")?;
    assert_eq!(recreated.recovery, RESTART_ROOT_GONE_RECOVERY);
    assert!(
        recreated.detail.contains("`.git` entry"),
        "{}",
        recreated.detail
    );
    // A failure over the recreated directory takes the restart route too;
    // one that already carries it keeps its own detail.
    let failed = settle_against_root::<u8>(&dir, had, Err(retry())).err();
    assert_eq!(
        failed.map(|f| f.recovery),
        Some(RESTART_ROOT_GONE_RECOVERY.to_string())
    );
    let own = AttemptFailure::new(
        CODE_ANALYSIS_FAILED,
        "own detail",
        RESTART_ROOT_GONE_RECOVERY,
    );
    let kept = settle_against_root::<u8>(&dir, had, Err(own)).err();
    assert_eq!(kept.map(|f| f.detail), Some("own detail".to_string()));
    // A cancelled attempt stays as it is: the caller settles the cancel.
    {
        use crate::analysis::cancellation::{
            AnalysisAbortKind, AnalysisCancellationToken, with_token,
        };
        let token = AnalysisCancellationToken::new();
        token.cancel(AnalysisAbortKind::Cancelled);
        let (done, failed) = with_token(&token, || {
            (
                settle_against_root(&dir, had, Ok(7)).map_err(|f| f.detail),
                settle_against_root::<u8>(&dir, had, Err(retry())).err(),
            )
        });
        assert_eq!(done, Ok(7));
        assert_eq!(
            failed.map(|f| f.recovery),
            Some("retry ripr_refresh".to_string())
        );
    }
    // A root that never had the entry (a directory below the top level) is
    // judged by the directory alone.
    assert_eq!(
        settle_against_root(&dir, false, Ok(7)).map_err(|f| f.detail),
        Ok(7)
    );

    std::fs::remove_dir_all(&dir).map_err(|error| error.to_string())?;
    for had in [true, false] {
        let refused = settle_against_root(&dir, had, Ok(7))
            .err()
            .ok_or("a finished attempt over a deleted root must fail")?;
        assert_eq!(refused.code, CODE_ANALYSIS_FAILED);
        assert_eq!(refused.recovery, RESTART_ROOT_GONE_RECOVERY);
        assert!(
            refused.detail.contains(&dir.display().to_string()),
            "{}",
            refused.detail
        );
    }
    let failed = settle_against_root::<u8>(&dir, true, Err(retry())).err();
    assert_eq!(
        failed.map(|f| f.recovery),
        Some(RESTART_ROOT_GONE_RECOVERY.to_string())
    );
    Ok(())
}

/// A refresh failure whose retry cannot succeed must not say retry: a
/// vanished root needs a restart, a shallow clone needs the history
/// fetch, and an untyped failure on a healthy repository still retries.
#[test]
fn check_failure_recovery_follows_the_cause_not_a_generic_retry() -> Result<(), String> {
    use crate::core_error::CoreError;
    let dir = std::env::temp_dir().join(format!("ripr-recovery-cause-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let git = |args: &[&str]| -> Result<(), String> {
        // The production Git runner: no second process owner in tests.
        let output = crate::git::run_git_output_with_deadline(
            &dir,
            args,
            Some(std::time::Duration::from_secs(30)),
        )
        .map_err(|error| error.to_string())?;
        output
            .status
            .success()
            .then_some(())
            .ok_or_else(|| format!("git {args:?} failed"))
    };
    git(&["init", "-q", "-b", "main"])?;
    let untyped = CoreError::message("git diff failed: transient");

    // With no commit yet the same call fails the same way, typed or not
    // (#20434): the untyped failure names the staged route, not a retry.
    let unborn_untyped = check_failure(&untyped, &dir, Some("main"), RefreshSource::Committed);
    assert!(
        unborn_untyped.recovery.contains("no commit yet")
            && !unborn_untyped.recovery.starts_with("retry ripr_refresh"),
        "{}",
        unborn_untyped.recovery
    );
    // A cancelled attempt was not failing for want of a commit, and the
    // staged call is already the route: both keep the retry.
    let cancelled_unborn: CoreError = crate::analysis::cancellation::AnalysisCancellation {
        kind: crate::analysis::cancellation::AnalysisAbortKind::Cancelled,
    }
    .into();
    for (error, base, source) in [
        (&cancelled_unborn, Some("main"), RefreshSource::Committed),
        (&untyped, Some("HEAD"), RefreshSource::Worktree),
    ] {
        let failure = check_failure(error, &dir, base, source);
        assert!(
            failure.recovery.starts_with("retry ripr_refresh"),
            "{}",
            failure.recovery
        );
    }
    // A typed base failure with no commit asks for no other `base`.
    let unborn = check_failure(
        &CoreError::base_unresolvable("no such base"),
        &dir,
        Some("gone"),
        RefreshSource::Committed,
    );
    assert!(
        unborn.recovery.contains("no commit yet"),
        "{}",
        unborn.recovery
    );
    git(&[
        "-c",
        "user.name=ripr fixture",
        "-c",
        "user.email=fixture@ripr.invalid",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "first",
    ])?;

    // Shallow clone: the fetch comes first and the retry is conditional.
    std::fs::write(dir.join(".git").join("shallow"), "0".repeat(40) + "\n")
        .map_err(|error| error.to_string())?;
    // The loader's own verdict, as its producers end their errors.
    let (diagnosis, is_shallow) =
        crate::analysis::no_merge_base_diagnosis(&dir, "main", "HEAD", None);
    assert!(
        is_shallow,
        "the fixture must be a shallow clone: {diagnosis}"
    );
    let shallow_text = format!("git diff failed: fatal: main...HEAD: no merge base. {diagnosis}");
    let no_base = CoreError::message(shallow_text.as_str());
    let shallow = check_failure(&no_base, &dir, Some("main"), RefreshSource::Committed);
    assert!(
        shallow.recovery.starts_with("fetch the missing history"),
        "{}",
        shallow.recovery
    );
    assert!(
        shallow.recovery.contains("fetch --unshallow"),
        "{}",
        shallow.recovery
    );
    assert!(
        shallow.recovery.contains(r#""base":"main""#),
        "{}",
        shallow.recovery
    );

    // Oversized diff scope: a nearer base, never the identical call.
    let oversized = CoreError::from(
        crate::diff_scope_guard::DiffScopeOversized::parser_at_least_changed_lines(
            100_000, 100_001,
        ),
    );
    let big = check_failure(&oversized, &dir, Some("HEAD~200"), RefreshSource::Committed);
    assert!(big.recovery.contains("nearer `base`"), "{}", big.recovery);
    assert!(
        big.recovery.contains("fails the same way"),
        "{}",
        big.recovery
    );
    // The merge base is where the comparison already starts, so it is
    // never offered as the nearer base, and the structured remedy says
    // no retry rather than leaving it unknown.
    assert!(
        !big.recovery.contains("the merge base of your branch"),
        "{}",
        big.recovery
    );
    assert!(
        big.recovery.contains("after the current merge base"),
        "{}",
        big.recovery
    );
    assert_eq!(
        crate::domain::RefusalRemedy::from_prose(&big.recovery).retry_stated,
        Some(false),
        "{}",
        big.recovery
    );

    // Not the missing-history failure: a cancellation or an unrelated
    // untyped error on a shallow clone keeps the plain retry.
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    git(&["init", "-q", "-b", "main"])?;
    std::fs::write(dir.join(".git").join("shallow"), "0".repeat(40) + "\n")
        .map_err(|error| error.to_string())?;
    let cancelled: CoreError = crate::analysis::cancellation::AnalysisCancellation {
        kind: crate::analysis::cancellation::AnalysisAbortKind::Cancelled,
    }
    .into();
    // Git's bare wording with no shallow verdict, and the unclassified
    // hint whose root path embeds the phrase, are not the verdict.
    let bare = CoreError::message("git diff failed: fatal: main...HEAD: no merge base");
    let root_phrase = CoreError::message(
        "git diff failed: fatal: bad object. Re-run `git -C /no merge base/This is a shallow clone, so diff main...HEAD` to see Git's full error.",
    );
    for error in [
        &cancelled,
        &CoreError::message("unrelated io failure"),
        &CoreError::message("diff_scope_oversized: at least 100001 changed lines exceed the limit"),
        &bare,
        &root_phrase,
    ] {
        let failure = check_failure(error, &dir, Some("main"), RefreshSource::Committed);
        assert!(
            failure.recovery.starts_with("retry ripr_refresh"),
            "{}",
            failure.recovery
        );
    }
    // The real wording, through the real Context wrapper, still matches.
    let wrapped = CoreError::message(shallow_text.as_str()).with_context("loading diff");
    let failure = check_failure(&wrapped, &dir, Some("main"), RefreshSource::Committed);
    assert!(
        failure.recovery.starts_with("fetch the missing history"),
        "{}",
        failure.recovery
    );
    // A typed kind wins over the shallow clone.
    let unresolved = CoreError::base_unresolvable("no such base");
    let typed = check_failure(&unresolved, &dir, Some("gone"), RefreshSource::Committed);
    assert!(
        typed.recovery.contains("different `base`"),
        "{}",
        typed.recovery
    );
    // Control: a repository with history keeps the retry route.
    let healthy = check_failure(&untyped, &dir, Some("main"), RefreshSource::Committed);
    assert!(
        healthy.recovery.starts_with("retry ripr_refresh"),
        "{}",
        healthy.recovery
    );
    // The oversized guard matches through a Context wrapper too.
    let wrapped_big = oversized.with_context("loading diff");
    let failure = check_failure(&wrapped_big, &dir, Some("main"), RefreshSource::Committed);
    assert!(
        failure.recovery.contains("nearer `base`"),
        "{}",
        failure.recovery
    );

    // Unrelated histories on a full clone: the loader says no shallow
    // clone, so the verdict tail is absent and the retry stays.
    let _ = std::fs::remove_file(dir.join(".git").join("shallow"));
    let (unrelated, is_shallow) =
        crate::analysis::no_merge_base_diagnosis(&dir, "main", "HEAD", None);
    assert!(!is_shallow, "{unrelated}");
    let failure = check_failure(
        &CoreError::message(format!("git diff failed: no merge base. {unrelated}")),
        &dir,
        Some("main"),
        RefreshSource::Committed,
    );
    assert!(
        failure.recovery.starts_with("retry ripr_refresh"),
        "{}",
        failure.recovery
    );

    // Deleted root: restart, never retry, for the untyped family and for
    // every typed kind that would otherwise retry or change `base`.
    std::fs::remove_dir_all(&dir).map_err(|error| error.to_string())?;
    for error in [
        untyped,
        CoreError::base_unresolvable("no such base"),
        CoreError::analysis_timeout("deadline passed"),
        CoreError::git_invocation_timeout("git diff", 1000, true),
        CoreError::message(shallow_text.as_str()),
    ] {
        let gone = check_failure(&error, &dir, Some("main"), RefreshSource::Committed);
        assert_eq!(gone.recovery, RESTART_ROOT_GONE_RECOVERY, "{error}");
    }
    assert!(RESTART_ROOT_GONE_RECOVERY.contains("--root"));
    assert_eq!(
        crate::domain::RefusalRemedy::from_prose(RESTART_ROOT_GONE_RECOVERY).retry_stated,
        Some(false)
    );
    assert!(!RESTART_ROOT_GONE_RECOVERY.starts_with("retry"));
    Ok(())
}

/// #15105 review: the detail is cut at `MAX_FAILURE_DETAIL_CHARS`, and the
/// default-base text lists up to five branch names. With the producer's
/// own wording and long branch names the cut lands inside the shared
/// text, never inside the mapping.
#[test]
fn a_truncated_check_failure_detail_keeps_the_whole_flag_mapping() {
    use crate::core_error::CoreError;
    let branches = [
        "develop/platform-runtime",
        "release/2026-q1-platform",
        "release/2026-q2-platform",
        "release/2026-q3-platform",
        "release/2026-q4-platform",
    ]
    .map(|name| format!("`{name}`"))
    .join(", ");
    let shared = format!(
        "could not resolve a default base (no origin/main, origin/master, or local main/master found). Other branches here: {branches}; for example `--base develop/platform-runtime`. Pass `--base <ref>` to diff against a specific ref, or run `ripr pilot --root .` for whole-repository exploration."
    );
    let root = std::env::temp_dir().join("long flag note root");
    let failure = check_failure(
        &CoreError::base_unresolvable(shared.as_str()),
        &root,
        None,
        RefreshSource::Committed,
    );
    assert!(
        shared.chars().count() + CLI_BASE_FLAG_NOTE.chars().count() > MAX_FAILURE_DETAIL_CHARS,
        "the fixture must exceed the bound to exercise the cut"
    );
    assert!(failure.detail.ends_with('…'), "{}", failure.detail);
    assert!(
        failure.detail.contains(CLI_BASE_FLAG_NOTE),
        "{}",
        failure.detail
    );
    assert!(
        failure.detail.contains("`release/2026-q4-platform`"),
        "the candidate list must survive the cut: {}",
        failure.detail
    );
}

/// #13096: a base refusal under an explicit committed request names
/// `source: "committed"` in every retry it prints. A base-only retry would
/// take the default input selection, which reads saved tracked edits on a
/// dirty tree and so analyzes different input than the refused request.
#[test]
fn base_refusal_retries_keep_the_requested_source() -> Result<(), String> {
    let root = std::env::temp_dir().join("base refusal root");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    for source in [RefreshSource::Committed, RefreshSource::Worktree] {
        for base in [None, Some("missing-base")] {
            let failure = check_failure(
                &crate::core_error::CoreError::base_unresolvable("no such ref"),
                &root,
                base,
                source,
            );
            let retries: Vec<Value> = failure
                .recovery
                .match_indices('{')
                .filter_map(|(begin, _)| {
                    let end = failure.recovery[begin..].find('}')? + begin + 1;
                    serde_json::from_str(&failure.recovery[begin..end]).ok()
                })
                .collect();
            if retries.is_empty() {
                return Err(format!("no JSON retry: {}", failure.recovery));
            }
            for retry in retries {
                assert_eq!(retry["source"], source.as_str(), "{}", failure.recovery);
            }
        }
    }
    Ok(())
}

#[test]
fn refused_output_recovery_preserves_root_base_and_source() -> Result<(), String> {
    for source in [RefreshSource::Committed, RefreshSource::Worktree] {
        for (kind, limitation_kind) in [
            (
                AnalysisOutcomeKind::AnalysisFailed,
                AnalysisLimitationKind::ProducerFailure,
            ),
            (
                AnalysisOutcomeKind::UnsupportedInput,
                AnalysisLimitationKind::CombinedHunkUnsupported,
            ),
        ] {
            let mut output = output(kind, 0, vec![limitation(limitation_kind)?])?;
            output.root = std::env::temp_dir().join("refused output root");
            output.base = Some("refused-output-base".to_string());
            let failure = Snapshot::from_output_admitted(
                &output,
                None,
                &super::super::repair_admission::SeamAdmission::unevaluated(),
                source,
            )
            .err()
            .ok_or("a refused producer outcome became a snapshot")?;
            assert!(
                failure.recovery.contains("refused output root"),
                "{}",
                failure.recovery
            );
            assert!(
                failure.recovery.contains("refused-output-base"),
                "{}",
                failure.recovery
            );
            let expected = if source == RefreshSource::Worktree {
                "--worktree --json"
            } else {
                "--committed --json"
            };
            assert!(failure.recovery.contains(expected), "{}", failure.recovery);
            let begin = failure.recovery.find('{').ok_or("missing MCP retry")?;
            let end = failure.recovery[begin..]
                .find('}')
                .map(|end| begin + end + 1)
                .ok_or("unfinished MCP retry")?;
            let arguments: Value = serde_json::from_str(&failure.recovery[begin..end])
                .map_err(|error| error.to_string())?;
            assert_eq!(arguments["source"], source.as_str());
            if kind == AnalysisOutcomeKind::AnalysisFailed {
                assert_eq!(arguments["base"], "refused-output-base");
            } else {
                assert_eq!(arguments["base"], "<revision>");
            }
        }
    }
    Ok(())
}

/// #9360: the omission disclosure pages on its own axis. A selection with
/// more omitted identities than one window used to render all of them
/// inside the non-pageable shell, so enough omissions failed the whole
/// listing with `result_too_large`. Now each response carries at most
/// [`OMITTED_WINDOW`] identities and `omitted_page` walks the rest
/// exactly once.
#[test]
fn omission_disclosure_pages_independently_of_items() -> Result<(), String> {
    let session = session_with_findings(700)?;
    let list = |omitted_offset: usize| -> Result<Value, String> {
        session
            .list_gaps(
                None,
                GapListWindow {
                    limit: Some(1),
                    omitted_offset,
                    ..GapListWindow::default()
                },
                &GapListFilter::default(),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)
    };
    let first = list(0)?;
    let total = first["omitted"].as_u64().ok_or("missing omitted count")? as usize;
    if total <= OMITTED_WINDOW {
        return Err(format!(
            "fixture must omit more than one window ({OMITTED_WINDOW}), got {total}"
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut document = first;
    let mut windows = 0usize;
    loop {
        let ids = document["omitted_items"]
            .as_array()
            .ok_or("omitted_items must be an array")?;
        if ids.len() > OMITTED_WINDOW {
            return Err(format!("window exceeded the cap: {}", ids.len()));
        }
        if document["omitted_page"]["returned"] != json!(ids.len()) {
            return Err(format!("returned must count the window: {document}"));
        }
        for item in ids {
            let id = item["canonical_id"].as_str().ok_or("omitted id")?;
            if !seen.insert(id.to_string()) {
                return Err(format!("omitted identity repeated across windows: {id}"));
            }
        }
        windows += 1;
        let page = &document["omitted_page"];
        match page["next_offset"].as_u64() {
            Some(next) => {
                if page["has_more"] != json!(true)
                    || document["continuation"]["next_omitted_page"]["arguments"]["omitted_offset"]
                        != json!(next)
                {
                    return Err(format!(
                        "continuation must name the next window: {document}"
                    ));
                }
                document = list(next as usize)?;
            }
            None => {
                if page["has_more"] != json!(false)
                    || !document["continuation"]["next_omitted_page"].is_null()
                {
                    return Err(format!("last window must close the route: {document}"));
                }
                break;
            }
        }
    }
    if seen.len() != total || windows < 2 {
        return Err(format!(
            "walk must cover every omission once: saw {} of {total} in {windows} windows",
            seen.len()
        ));
    }
    // A past-end window is an empty disclosed window at the echoed offset.
    let past = list(total + 50)?;
    if past["omitted_items"] != json!([])
        || past["omitted_page"]["offset"] != json!(total + 50)
        || past["omitted_page"]["has_more"] != json!(false)
    {
        return Err(format!("past-end window must be empty and closed: {past}"));
    }
    Ok(())
}

/// #9360 review: the omission window is byte-bound as well as
/// count-bound. Long canonical identities used to make a 200-entry
/// window outgrow the document ceiling; now the window stops at its byte
/// budget and the walk still covers every omission once.
#[test]
fn long_omitted_identities_are_byte_fitted_and_fully_walked() -> Result<(), String> {
    let session = session_with_padded_findings(700, 600)?;
    let list = |omitted_offset: usize| -> Result<Value, String> {
        session
            .list_gaps(
                None,
                GapListWindow {
                    limit: Some(1),
                    omitted_offset,
                    ..GapListWindow::default()
                },
                &GapListFilter::default(),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| format!("window at {omitted_offset} failed: {}", failure.detail))
    };
    let mut document = list(0)?;
    let total = document["omitted"]
        .as_u64()
        .ok_or("missing omitted count")?;
    let mut seen = std::collections::BTreeSet::new();
    let mut shortened = false;
    loop {
        let ids = document["omitted_items"]
            .as_array()
            .ok_or("omitted_items must be an array")?;
        if ids.is_empty() {
            return Err(format!("a window must make progress: {document}"));
        }
        shortened |=
            ids.len() < OMITTED_WINDOW && document["omitted_page"]["has_more"] == json!(true);
        for item in ids {
            let id = item["canonical_id"].as_str().ok_or("omitted id")?;
            if !seen.insert(id.to_string()) {
                return Err(format!("omitted identity repeated: {id}"));
            }
        }
        match document["omitted_page"]["next_offset"].as_u64() {
            Some(next) => {
                let next = usize::try_from(next).map_err(|error| error.to_string())?;
                document = list(next)?;
            }
            None => break,
        }
    }
    if !shortened {
        return Err("fixture must exercise the byte budget, not only the count cap".into());
    }
    if seen.len() as u64 != total {
        return Err(format!("walk saw {} of {total} omissions", seen.len()));
    }
    Ok(())
}

/// #9360 review: each continuation route replays the whole request and
/// advances only its own axis. Following `next_page` keeps the requested
/// omission window; following `next_omitted_page` keeps the filters and
/// item window.
#[test]
fn continuation_routes_preserve_the_other_axis() -> Result<(), String> {
    let session = session_with_findings(700)?;
    let filter = GapListFilter {
        file: Some("src".to_string()),
        ..GapListFilter::default()
    };
    let document = session
        .list_gaps(
            None,
            GapListWindow {
                offset: 1,
                limit: Some(2),
                omitted_offset: 5,
                ..GapListWindow::default()
            },
            &filter,
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(|failure| failure.detail)?;
    let next_page = &document["continuation"]["next_page"]["arguments"];
    if next_page["omitted_offset"] != json!(5) || next_page["file"] != json!("src") {
        return Err(format!(
            "next_page lost the omission window or filter: {next_page}"
        ));
    }
    let next_omitted = &document["continuation"]["next_omitted_page"]["arguments"];
    if next_omitted["offset"] != json!(1)
        || next_omitted["limit"] != json!(2)
        || next_omitted["file"] != json!("src")
        || next_omitted["snapshot_id"] != document["snapshot_id"]
    {
        return Err(format!(
            "next_omitted_page lost the item window or filter: {next_omitted}"
        ));
    }
    Ok(())
}

/// Following both opt-in routes walks each axis once, with no cross-axis
/// inventory replay. The expected identities come from the stored selection.
#[test]
fn independent_continuations_cover_both_axes_without_replay() -> Result<(), String> {
    use std::collections::BTreeSet;

    let session = session_with_findings(700)?;
    let snapshot = session
        .active_snapshot(None)
        .map_err(|failure| failure.detail)?;
    let expected_items: BTreeSet<String> = snapshot
        .selection
        .selected_ids()
        .map(str::to_string)
        .collect();
    let expected_omitted: BTreeSet<String> = snapshot
        .selection
        .omitted
        .iter()
        .map(|item| item.canonical_id.clone())
        .collect();
    if expected_items.len() < 3 || expected_omitted.len() <= OMITTED_WINDOW {
        return Err("fixture must cover multiple item and omission pages".into());
    }
    let filter = GapListFilter {
        file: Some("src".to_string()),
        ..GapListFilter::default()
    };
    let list = |args: &Value| -> Result<Value, String> {
        if args["snapshot_id"] != json!(snapshot.snapshot_id)
            || args["file"] != json!("src")
            || args["limit"] != json!(2)
            || args["independent_pages"] != json!(true)
        {
            return Err(format!("continuation lost a binding: {args}"));
        }
        let offset = args["offset"].as_u64().ok_or("missing offset")? as usize;
        let omitted_offset = args
            .get("omitted_offset")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        session
            .list_gaps(
                Some(&snapshot.snapshot_id),
                GapListWindow {
                    offset,
                    omitted_offset,
                    limit: Some(2),
                    independent_pages: true,
                },
                &filter,
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)
    };
    let first = list(&json!({
        "snapshot_id": snapshot.snapshot_id,
        "file": "src",
        "limit": 2,
        "offset": 0,
        "independent_pages": true,
    }))?;
    let mut items = BTreeSet::new();
    let mut omitted = BTreeSet::new();
    let collect =
        |document: &Value, key: &str, seen: &mut BTreeSet<String>| -> Result<(), String> {
            for entry in document[key].as_array().ok_or("missing array")? {
                let id = entry["canonical_id"].as_str().ok_or("missing id")?;
                if !seen.insert(id.to_string()) {
                    return Err(format!("repeated {key}: {id}"));
                }
            }
            Ok(())
        };
    collect(&first, "items", &mut items)?;
    collect(&first, "omitted_items", &mut omitted)?;
    let mut item_route = first.pointer("/continuation/next_page/arguments").cloned();
    let mut omission_route = first
        .pointer("/continuation/next_omitted_page/arguments")
        .cloned();
    let mut item_pages = 0;
    while let Some(args) = item_route {
        let doc = list(&args)?;
        if doc["omitted_items"] != json!([]) || doc["omitted_page"]["has_more"] != json!(false) {
            return Err(format!("item continuation replayed omissions: {doc}"));
        }
        collect(&doc, "items", &mut items)?;
        item_route = doc.pointer("/continuation/next_page/arguments").cloned();
        item_pages += 1;
        if item_pages > expected_items.len() {
            return Err("item walk did not terminate".into());
        }
    }
    let mut omission_pages = 0;
    while let Some(args) = omission_route {
        let doc = list(&args)?;
        if doc["items"] != json!([]) || doc["page"]["has_more"] != json!(false) {
            return Err(format!("omission continuation replayed items: {doc}"));
        }
        collect(&doc, "omitted_items", &mut omitted)?;
        omission_route = doc
            .pointer("/continuation/next_omitted_page/arguments")
            .cloned();
        omission_pages += 1;
        if omission_pages > expected_omitted.len() {
            return Err("omission walk did not terminate".into());
        }
    }
    if item_pages == 0
        || omission_pages == 0
        || items != expected_items
        || omitted != expected_omitted
    {
        return Err(format!(
            "walk coverage mismatch: items {} / {}, omissions {} / {}",
            items.len(),
            expected_items.len(),
            omitted.len(),
            expected_omitted.len()
        ));
    }
    let changed = session_with_findings(701)?;
    let failure = changed
        .list_gaps(
            Some(&snapshot.snapshot_id),
            GapListWindow {
                independent_pages: true,
                ..GapListWindow::default()
            },
            &filter,
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .err()
        .ok_or("stale pin accepted")?;
    if failure.code != CODE_STALE_SNAPSHOT {
        return Err(format!("wrong stale refusal: {failure:?}"));
    }
    Ok(())
}

#[test]
fn independent_omission_route_uses_filtered_end_and_respects_envelope() -> Result<(), String> {
    let session = session_with_findings(700)?;
    let snapshot = session
        .active_snapshot(None)
        .map_err(|failure| failure.detail)?;
    let selected: std::collections::BTreeSet<&str> = snapshot.selection.selected_ids().collect();
    let file = snapshot
        .items
        .iter()
        .find(|item| selected.contains(item.canonical_id.as_str()))
        .ok_or("no selected item")?
        .file
        .clone();
    let filter = GapListFilter {
        file: Some(file),
        ..GapListFilter::default()
    };
    let window = GapListWindow {
        limit: Some(1),
        independent_pages: true,
        ..GapListWindow::default()
    };
    let page = session
        .list_gaps(
            Some(&snapshot.snapshot_id),
            window,
            &filter,
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(|failure| failure.detail)?;
    let filtered = page["filtered"].as_u64().ok_or("missing filtered count")?;
    if filtered == 0 || filtered >= selected.len() as u64 {
        return Err(format!(
            "fixture must select a strict nonempty subset: {page}"
        ));
    }
    let args = &page["continuation"]["next_omitted_page"]["arguments"];
    if args["offset"] != json!(filtered)
        || args["file"] != json!(filter.file)
        || args["snapshot_id"] != json!(snapshot.snapshot_id)
        || args["independent_pages"] != json!(true)
    {
        return Err(format!(
            "omission route lost filtered end or binding: {args}"
        ));
    }
    let size = crate::mcp::protocol::structured_envelope_bytes(&page)?;
    let fit = session
        .list_gaps(Some(&snapshot.snapshot_id), window, &filter, size)
        .map_err(|failure| format!("exact-fit envelope refused: {}", failure.detail))?;
    let fitted_size = crate::mcp::protocol::structured_envelope_bytes(&fit)?;
    if fitted_size > size {
        return Err("fitted envelope exceeded budget".into());
    }
    match session.list_gaps(
        Some(&snapshot.snapshot_id),
        window,
        &filter,
        size.saturating_sub(1),
    ) {
        Ok(smaller) => {
            let actual = crate::mcp::protocol::structured_envelope_bytes(&smaller)?;
            if actual >= size {
                return Err("smaller budget admitted oversized envelope".into());
            }
        }
        Err(failure) if failure.code == CODE_RESULT_TOO_LARGE => {}
        Err(failure) => return Err(format!("unexpected boundary refusal: {failure:?}")),
    }
    Ok(())
}

/// #6021: an aggregate listing too large for one wire response degrades
/// to disclosed pages. The old behavior returned the whole budget-
/// approved document and let the tool envelope fail `result_too_large`
/// after approval — the approved-then-dead sequence. Now the default
/// call byte-fills one wire-fitting page, discloses the window, and
/// walking `page.next_offset` covers the selection exactly once.
#[test]
fn oversized_aggregate_listing_pages_instead_of_dying_after_budget_approval() -> Result<(), String>
{
    let session = session_with_findings(700)?;
    let document = session
        .list_gaps(
            None,
            GapListWindow::default(),
            &GapListFilter::default(),
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(|failure| failure.detail)?;

    // The page itself must fit the wire envelope end to end, with the
    // advertised structured copy intact: the tool declares an
    // outputSchema, so a paged success may not drop structuredContent
    // (#6021 review).
    let envelope =
        crate::mcp::protocol::tool_result(document.clone(), crate::mcp::MAX_RESPONSE_BYTES)
            .map_err(|error| format!("paged listing must ship: {error}"))?;
    let envelope_bytes = serde_json::to_vec(&envelope).map_err(|error| error.to_string())?;
    if envelope_bytes.len() > crate::mcp::MAX_RESPONSE_BYTES {
        return Err(format!(
            "the paged envelope must fit the wire bound, got {} bytes",
            envelope_bytes.len()
        ));
    }
    if envelope.get("structuredContent").is_none() {
        return Err(
            "a paged listing must keep its structured result; the page trim must size the \
                 double envelope, not fall back to text-only"
                .to_string(),
        );
    }
    // A byte-filled page must actually sit at the tool document ceiling.
    let document_bytes = serde_json::to_vec(&document).map_err(|error| error.to_string())?;
    if document_bytes.len() > crate::mcp::MAX_TOOL_DOCUMENT_BYTES {
        return Err(format!(
            "the default page must respect the tool document ceiling, got {} bytes",
            document_bytes.len()
        ));
    }

    let selected = document
        .pointer("/selected")
        .and_then(Value::as_u64)
        .ok_or_else(|| "list lost its selected count".to_string())?;
    let returned = document
        .pointer("/page/returned")
        .and_then(Value::as_u64)
        .ok_or_else(|| "list lost its page window".to_string())?;
    if returned == 0 || returned >= selected {
        return Err(format!(
            "a byte-filled page must be partial: returned {returned} of {selected}"
        ));
    }
    if document.pointer("/page/has_more").and_then(Value::as_bool) != Some(true) {
        return Err("a partial page must disclose has_more".to_string());
    }
    if document
        .pointer("/page/next_offset")
        .and_then(Value::as_u64)
        != Some(returned)
    {
        return Err("next_offset must resume after the returned page".to_string());
    }
    if document
        .pointer("/items")
        .and_then(Value::as_array)
        .map(|items| items.len())
        != Some(returned as usize)
    {
        return Err("items must carry exactly the returned page".to_string());
    }
    if document
        .pointer("/continuation/next_page/tool")
        .and_then(Value::as_str)
        != Some("ripr_list_gaps")
    {
        return Err("a partial page must name the next-page route".to_string());
    }
    // The generated next-page route pins the snapshot identity, so a
    // refresh between pages fails closed with stale_snapshot instead of
    // silently mixing snapshots (#6021 review).
    let snapshot_id = document
        .pointer("/snapshot_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "list lost its snapshot identity".to_string())?
        .to_string();
    if document
        .pointer("/continuation/next_page/arguments/snapshot_id")
        .and_then(Value::as_str)
        != Some(snapshot_id.as_str())
    {
        return Err(format!(
            "next_page must pin the snapshot identity {snapshot_id}: {document}"
        ));
    }

    // Walking next_offset covers the selection exactly once, in order,
    // ending in a disclosed final page.
    let mut seen = std::collections::BTreeSet::new();
    let mut pages = 0usize;
    let mut offset = 0usize;
    loop {
        let document = session
            .list_gaps(
                None,
                GapListWindow {
                    offset,
                    limit: None,
                    ..GapListWindow::default()
                },
                &GapListFilter::default(),
                crate::mcp::MAX_RESPONSE_BYTES,
            )
            .map_err(|failure| failure.detail)?;
        let ids = document
            .pointer("/items")
            .and_then(Value::as_array)
            .ok_or_else(|| "page lost its items".to_string())?;
        if ids.is_empty() {
            return Err(format!("page at offset {offset} returned no items"));
        }
        for id in ids {
            let id = id
                .pointer("/canonical_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "item summary lost its identity".to_string())?;
            if !seen.insert(id.to_string()) {
                return Err(format!("identity {id} appeared on two pages"));
            }
        }
        pages += 1;
        match document.pointer("/page/has_more").and_then(Value::as_bool) {
            Some(true) => {
                offset = document
                    .pointer("/page/next_offset")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| "has_more without next_offset".to_string())?
                    as usize;
            }
            Some(false) => break,
            other => return Err(format!("page lost has_more: {other:?}")),
        }
        if pages > selected as usize {
            return Err("paging must terminate".to_string());
        }
    }
    if seen.len() != selected as usize {
        return Err(format!(
            "walked {} identities but the selection holds {selected}",
            seen.len()
        ));
    }

    // An explicit limit caps the page and is disclosed.
    let limited = session
        .list_gaps(
            None,
            GapListWindow {
                offset: 0,
                limit: Some(1),
                ..GapListWindow::default()
            },
            &GapListFilter::default(),
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(|failure| failure.detail)?;
    if limited.pointer("/page/limit").and_then(Value::as_u64) != Some(1)
        || limited.pointer("/page/returned").and_then(Value::as_u64) != Some(1)
        || limited.pointer("/page/has_more").and_then(Value::as_bool) != Some(true)
    {
        return Err(format!(
            "an explicit limit must cap and disclose: {limited}"
        ));
    }
    // An offset past the selection is an empty disclosed page, not an
    // error, and the window echoes the requested offset rather than the
    // clamped slice start (#6021 review).
    let requested_offset = selected as usize + 5;
    let beyond = session
        .list_gaps(
            None,
            GapListWindow {
                offset: requested_offset,
                limit: None,
                ..GapListWindow::default()
            },
            &GapListFilter::default(),
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(|failure| failure.detail)?;
    if beyond
        .pointer("/items")
        .and_then(Value::as_array)
        .map(|items| !items.is_empty())
        != Some(false)
        || beyond.pointer("/page/has_more").and_then(Value::as_bool) != Some(false)
        || beyond.pointer("/page/next_offset") != Some(&Value::Null)
        || beyond.pointer("/page/offset").and_then(Value::as_u64) != Some(requested_offset as u64)
    {
        return Err(format!(
            "an offset past the selection must be an empty final page echoing the request: {beyond}"
        ));
    }
    Ok(())
}

/// #6021: below the wire ceiling the default listing still ships the
/// whole selection in one page — the small-workspace contract is
/// unchanged apart from the added page disclosure.
#[test]
fn fitting_listing_ships_whole_with_a_closed_page_window() -> Result<(), String> {
    let session = session_with_findings(3)?;
    let document = session
        .list_gaps(
            None,
            GapListWindow::default(),
            &GapListFilter::default(),
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(|failure| failure.detail)?;
    if document.pointer("/selected").and_then(Value::as_u64) != Some(3)
        || document
            .pointer("/items")
            .and_then(Value::as_array)
            .map(|items| items.len())
            != Some(3)
    {
        return Err(format!("small selection must ship whole: {document}"));
    }
    if document.pointer("/page/has_more").and_then(Value::as_bool) != Some(false)
        || document.pointer("/page/next_offset") != Some(&Value::Null)
        || document.pointer("/page/returned").and_then(Value::as_u64) != Some(3)
    {
        return Err(format!(
            "a complete listing must close its window: {document}"
        ));
    }
    let envelope = crate::mcp::protocol::tool_result(document, crate::mcp::MAX_RESPONSE_BYTES)
        .map_err(|error| format!("small listing must ship: {error}"))?;
    if envelope.get("structuredContent").is_none() {
        return Err("a fitting listing must keep structuredContent".to_string());
    }
    Ok(())
}

/// #9895: the refusal recovery names what the caller can change. A
/// shell that overflows only because of the echoed filter value names
/// the filter; a shell that overflows on its own keeps the snapshot
/// identity route.
#[test]
fn list_gaps_overflow_recovery_names_the_shrinkable_cause() -> Result<(), String> {
    let session = session_with_findings(2)?;
    // An empty page at a past-end offset with no filter echo IS the
    // no-echo shell probe: its envelope sizes every later comparison.
    let shell_probe = session
        .list_gaps(
            None,
            GapListWindow {
                offset: 10,
                limit: None,
                ..GapListWindow::default()
            },
            &GapListFilter::default(),
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(|failure| failure.detail)?;
    let shell_envelope = crate::mcp::protocol::structured_envelope_bytes(&shell_probe)
        .map_err(|error| error.to_string())?;
    // A budget the no-echo shell fits with slack to spare: only the
    // echoed filter can push the with-filter shell past it.
    let filter_budget = shell_envelope + 64;
    let huge_echo = GapListFilter {
        file: Some("x".repeat(4_000)),
        ..GapListFilter::default()
    };
    let filter_refusal: AttemptFailure = match session.list_gaps(
        None,
        GapListWindow::default(),
        &huge_echo,
        filter_budget,
    ) {
        Ok(value) => {
            return Err(format!(
                "a 4000-character filter echo must overflow the {filter_budget}-byte budget: {value}"
            ));
        }
        Err(failure) => failure,
    };
    if filter_refusal.code != CODE_RESULT_TOO_LARGE
        || filter_refusal.recovery != RECOVERY_GAP_LIST_FILTER_TOO_LARGE
    {
        return Err(format!(
            "filter-driven overflow must name the filter: {filter_refusal:?}"
        ));
    }
    // No filter echo at all: a budget a few bytes below the same shell
    // refuses with the identity route, because nothing caller-side can
    // shrink the disclosure. (The probe's past-end offset renders one
    // byte longer than the default window's, hence the margin.)
    let identity_refusal = match session.list_gaps(
        None,
        GapListWindow::default(),
        &GapListFilter::default(),
        shell_envelope.saturating_sub(4),
    ) {
        Ok(value) => {
            return Err(format!(
                "a budget below the empty shell must refuse: {value}"
            ));
        }
        Err(failure) => failure,
    };
    if identity_refusal.code != CODE_RESULT_TOO_LARGE
        || identity_refusal.recovery != RECOVERY_GAP_LIST_IDENTITY_ROUTE
    {
        return Err(format!(
            "shell-driven overflow must keep the identity route: {identity_refusal:?}"
        ));
    }
    Ok(())
}

/// #9895 review: the document-branch attribution charges the same
/// `reserve` margin the page budget charges. A shell that fits raw at
/// the zero offset but overflows once the echoed window gains a digit
/// (a past-end offset renders longer than the zero-page shell probe) is
/// still echo-driven and must name the filter, not the identity route.
/// The reserve-only negative control — shell plus reserve over the
/// ceiling, the final rendered document under it — must keep shipping.
#[test]
fn document_branch_attribution_charges_the_page_metadata_reserve() -> Result<(), String> {
    let session = session_with_findings(2)?;
    let window = |offset: usize| GapListWindow {
        offset,
        limit: None,
        ..GapListWindow::default()
    };
    let echo = |len: usize| GapListFilter {
        file: Some("x".repeat(len)),
        ..GapListFilter::default()
    };
    let refuses_at_offset_zero = |len: usize| -> Result<bool, String> {
        match session.list_gaps(None, window(0), &echo(len), crate::mcp::MAX_RESPONSE_BYTES) {
            Ok(_) => Ok(false),
            Err(failure) if failure.code == CODE_RESULT_TOO_LARGE => Ok(true),
            Err(failure) => Err(format!("unexpected refusal: {failure:?}")),
        }
    };
    // Largest echo whose zero-offset page still ships: the document
    // guard measures the raw document against MAX_TOOL_DOCUMENT_BYTES,
    // and the envelope stays clear (the double envelope only exceeds the
    // wire budget well above the document ceiling), so the search edge
    // sits exactly at the document ceiling.
    let (mut low, mut high) = (0usize, 70_000usize);
    while low < high {
        let mid = (low + high).div_ceil(2);
        if refuses_at_offset_zero(mid)? {
            high = mid - 1;
        } else {
            low = mid;
        }
    }
    let edge_echo = low;
    if session
        .list_gaps(
            None,
            window(0),
            &echo(edge_echo),
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .is_err()
    {
        return Err("the edge echo must still ship at offset zero".to_string());
    }
    // One more window digit (offset ten renders two digits) pushes the
    // final document past the ceiling; without the echo the shell fits
    // with reserve to spare, so the attribution must name the filter.
    let metadata_refusal = match session.list_gaps(
        None,
        window(10),
        &echo(edge_echo),
        crate::mcp::MAX_RESPONSE_BYTES,
    ) {
        Ok(value) => {
            return Err(format!(
                "the echoed window metadata must tip the edge echo over: {value}"
            ));
        }
        Err(failure) => failure,
    };
    if metadata_refusal.code != CODE_RESULT_TOO_LARGE
        || metadata_refusal.recovery != RECOVERY_GAP_LIST_FILTER_TOO_LARGE
    {
        return Err(format!(
            "echo-driven document overflow must name the filter: {metadata_refusal:?}"
        ));
    }
    // Reserve-only negative control: 255 fewer echo bytes leave the
    // shell plus reserve under the ceiling even though the shell alone
    // is within 256 bytes of it; the widest window echo (20 digits)
    // must still ship.
    let reserve_echo = edge_echo.saturating_sub(255);
    if session
        .list_gaps(
            None,
            window(usize::MAX),
            &echo(reserve_echo),
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .is_err()
    {
        return Err(
            "reserve exhaustion alone must not refuse: the rendered document fits".to_string(),
        );
    }
    Ok(())
}

/// #7768: the pager's structured-envelope fit decision runs on the
/// caller's id-aware budget. One byte below the empty-page envelope
/// (the minimum page) refuses typed with the current snapshot bound;
/// one byte below the whole listing bisects to a smaller structured
/// page with its continuation intact instead of shipping an envelope
/// the wire must replace.
#[test]
fn list_gaps_honors_the_id_aware_envelope_budget() -> Result<(), String> {
    let session = session_with_findings(4)?;
    let whole = session
        .list_gaps(
            None,
            GapListWindow::default(),
            &GapListFilter::default(),
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(|failure| failure.detail)?;
    let whole_items = whole
        .pointer("/items")
        .and_then(Value::as_array)
        .ok_or_else(|| "whole listing lost its items".to_string())?
        .len();
    let snapshot_id = whole["snapshot_id"]
        .as_str()
        .ok_or("whole listing lost its snapshot identity")?
        .to_string();
    let no_match = GapListFilter {
        file: Some("src/no-such-file.rs".to_string()),
        ..GapListFilter::default()
    };
    let empty = session
        .list_gaps(
            None,
            GapListWindow::default(),
            &no_match,
            crate::mcp::MAX_RESPONSE_BYTES,
        )
        .map_err(|failure| failure.detail)?;
    let empty_bytes = crate::mcp::protocol::structured_envelope_bytes(&empty)
        .map_err(|error| error.to_string())?;
    let refusal = session.list_gaps(None, GapListWindow::default(), &no_match, empty_bytes - 1);
    let checked: Result<(), String> = match refusal {
        Ok(value) => Err(format!(
            "a budget below the empty page must refuse typed: {value}"
        )),
        Err(failure) => {
            if failure.code != CODE_RESULT_TOO_LARGE
                || !failure.detail.contains("even one page")
                || !failure.detail.contains(&(empty_bytes - 1).to_string())
                || failure
                    .data
                    .pointer("/current_snapshot_id")
                    .and_then(Value::as_str)
                    != Some(snapshot_id.as_str())
            {
                return Err(format!(
                    "the empty-page refusal lost its typed shape or identity: {failure:?}"
                ));
            }
            Ok(())
        }
    };
    checked?;
    let whole_bytes = crate::mcp::protocol::structured_envelope_bytes(&whole)
        .map_err(|error| error.to_string())?;
    let truncated = session
        .list_gaps(
            None,
            GapListWindow::default(),
            &GapListFilter::default(),
            whole_bytes - 1,
        )
        .map_err(|failure| format!("a one-byte-narrower budget must still page: {failure:?}"))?;
    let returned = truncated
        .pointer("/page/returned")
        .and_then(Value::as_u64)
        .ok_or("truncated page lost its window")?;
    if returned == 0
        || returned as usize >= whole_items
        || truncated.pointer("/page/has_more").and_then(Value::as_bool) != Some(true)
        || truncated.pointer("/page/next_offset").is_none()
        || truncated
            .pointer("/items")
            .and_then(Value::as_array)
            .is_none()
    {
        return Err(format!(
            "the truncated page must make progress and disclose the window: {truncated}"
        ));
    }
    let truncated_bytes = crate::mcp::protocol::structured_envelope_bytes(&truncated)
        .map_err(|error| error.to_string())?;
    if truncated_bytes > whole_bytes - 1 {
        return Err(format!(
            "the truncated page must fit the narrowed budget: {truncated_bytes} > {}",
            whole_bytes - 1
        ));
    }
    Ok(())
}

#[test]
fn snapshot_resource_binds_identity_and_typed_outcome() -> Result<(), String> {
    let session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
    let current = session
        .last_good
        .as_ref()
        .ok_or_else(|| "missing snapshot".to_string())?
        .snapshot_id
        .clone();
    let document = session
        .snapshot_document(&current)
        .map_err(|failure| failure.detail)?;
    if document.pointer("/schema_version").and_then(Value::as_str) != Some(SNAPSHOT_SCHEMA_VERSION)
    {
        return Err(format!("snapshot resource lost its schema: {document}"));
    }
    if document.pointer("/snapshot_id").and_then(Value::as_str) != Some(current.as_str()) {
        return Err("snapshot resource lost its identity".to_string());
    }
    if document.pointer("/outcome/kind").and_then(Value::as_str) != Some("complete_no_findings") {
        return Err(format!(
            "snapshot resource lost the typed outcome: {document}"
        ));
    }
    Ok(())
}

#[test]
fn unknown_item_fails_closed_and_never_fabricates_evidence() -> Result<(), String> {
    let session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
    expect_code(session.get_gap("gap:missing", None), CODE_ITEM_NOT_FOUND)?;
    Ok(())
}

#[test]
fn session_document_projects_attempt_state_and_built_in_profile() -> Result<(), String> {
    let session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
    let document = session.session_document(&SessionProfile::built_in());
    if document.pointer("/attempt_state").and_then(Value::as_str) != Some("completed") {
        return Err(format!("completed session state drifted: {document}"));
    }
    if document
        .pointer("/profile/project_config")
        .and_then(Value::as_str)
        != Some("built_in_defaults")
    {
        return Err(format!(
            "built-in profile must disclose its defaults posture: {document}"
        ));
    }
    if document.pointer("/profile/support").and_then(Value::as_str) != Some("built_in_defaults") {
        return Err(format!(
            "built-in profile lost its support fact: {document}"
        ));
    }
    let limitations = document
        .pointer("/limitations")
        .and_then(Value::as_array)
        .ok_or_else(|| "session lost its limitations".to_string())?;
    let text = serde_json::to_string(limitations).map_err(|error| error.to_string())?;
    if !text.contains("no workspace ripr.toml was loaded") {
        return Err(format!(
            "a defaults session must disclose the missing config: {text}"
        ));
    }
    if document
        .pointer("/last_completed_snapshot/snapshot_id")
        .is_none()
    {
        return Err("session lost its last completed snapshot identity".to_string());
    }
    if document.pointer("/analysis_outcome/kind").is_none() {
        return Err("session lost its typed analysis outcome".to_string());
    }
    let profile = SessionProfile::built_in();
    if profile.languages.is_empty() {
        return Err("built-in profile must name at least one language".to_string());
    }
    Ok(())
}

/// #6825: the session profile resolves the workspace's own
/// configuration, so a Python-enabled workspace discloses `loaded` with
/// its config identity and the enabled language — never a rust-only
/// built-in default.
#[test]
fn session_profile_resolves_the_workspace_configuration() -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-mcp-profile-resolve-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;

    // No config: built-in defaults (no python markers in an empty root).
    let defaults = SessionProfile::resolve(Some(&root));
    if defaults.languages != vec!["rust".to_string()]
        || defaults.posture != SessionConfigPosture::BuiltInDefaults
    {
        return Err(format!(
            "a config-less empty root must keep built-in defaults: {defaults:?}"
        ));
    }
    let document = crate::mcp::workspace::WorkspaceSession::default().session_document(&defaults);
    let limitations = document
        .pointer("/limitations")
        .and_then(Value::as_array)
        .ok_or_else(|| "session lost its limitations".to_string())?;
    let text = serde_json::to_string(limitations).map_err(|error| error.to_string())?;
    if !text.contains("no workspace ripr.toml was loaded") {
        return Err(format!("defaults posture must be disclosed: {text}"));
    }

    // A python-enabled workspace: loaded posture with the config
    // identity and the enabled language. Python-only (#4252): a build
    // without `lang-python` refuses the enabled language at load, so
    // the loaded posture is not observable there.
    #[cfg(feature = "lang-python")]
    {
        std::fs::write(
            root.join("ripr.toml"),
            "[languages]\nenabled = [\"python\"]\n",
        )
        .map_err(|error| error.to_string())?;
        let loaded = SessionProfile::resolve(Some(&root));
        match &loaded.posture {
            SessionConfigPosture::Loaded { identity }
                if identity.starts_with("fnv1a64:") && loaded.languages == vec!["python"] => {}
            other => {
                return Err(format!(
                    "a python-enabled workspace must project loaded with its language: {other:?}"
                ));
            }
        }
        let document = crate::mcp::workspace::WorkspaceSession::default().session_document(&loaded);
        if document.pointer("/profile/config_identity").is_none() {
            return Err(format!(
                "a loaded profile must publish its config identity: {document}"
            ));
        }
        let limitations = document
            .pointer("/limitations")
            .and_then(Value::as_array)
            .ok_or_else(|| "session lost its limitations".to_string())?;
        let text = serde_json::to_string(limitations).map_err(|error| error.to_string())?;
        if text.contains("could not be loaded") || !text.contains("re-resolves") {
            return Err(format!(
                "a loaded profile must carry only the startup-freshness disclosure: {text}"
            ));
        }
    }

    // A present but unparseable config: detected-not-loaded, refresh
    // fails closed with config_invalid.
    std::fs::write(root.join("ripr.toml"), "not valid toml =\n")
        .map_err(|error| error.to_string())?;
    let detected = SessionProfile::resolve(Some(&root));
    if detected.posture != SessionConfigPosture::DetectedNotLoaded
        || detected.languages != vec!["rust".to_string()]
    {
        return Err(format!(
            "an unparseable ripr.toml must project detected-not-loaded: {detected:?}"
        ));
    }
    let document = crate::mcp::workspace::WorkspaceSession::default().session_document(&detected);
    let limitations = document
        .pointer("/limitations")
        .and_then(Value::as_array)
        .ok_or_else(|| "session lost its limitations".to_string())?;
    let text = serde_json::to_string(limitations).map_err(|error| error.to_string())?;
    if !text.contains("config_invalid") {
        return Err(format!(
            "detected-not-loaded must name the refresh failure: {text}"
        ));
    }

    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn failure_detail_is_bounded_and_documents_carry_schema() -> Result<(), String> {
    let long = "x".repeat(MAX_FAILURE_DETAIL_CHARS * 2);
    let failure = AttemptFailure::new(CODE_ANALYSIS_FAILED, long, "retry");
    if failure.detail.chars().count() > MAX_FAILURE_DETAIL_CHARS + 1 {
        return Err(format!(
            "failure detail was not bounded: {}",
            failure.detail.len()
        ));
    }
    let document = failure.document(REFRESH_SCHEMA_VERSION);
    if document.pointer("/schema_version").and_then(Value::as_str) != Some(REFRESH_SCHEMA_VERSION)
        || document.pointer("/failure/code").and_then(Value::as_str) != Some(CODE_ANALYSIS_FAILED)
    {
        return Err(format!("failure document lost its contract: {document}"));
    }
    Ok(())
}

#[test]
fn refresh_limitations_state_cancel_aborts_the_attempt_without_commit() -> Result<(), String> {
    // A cancel notification or stdin EOF aborts the running analysis; the
    // attempt settles as failed and commits nothing (#18022, superseding the
    // cancel-still-commits wording of #5254 item 2).
    let session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
    let document = refresh_document(&session);
    let limitations = document
        .pointer("/limitations")
        .and_then(Value::as_array)
        .ok_or_else(|| "refresh document lost its limitations".to_string())?;
    let text = serde_json::to_string(limitations).map_err(|error| error.to_string())?;
    if !text
        .contains("aborts the analysis through the bounded cancellation a termination signal uses")
        || !text.contains("commits nothing and keeps the last-known-good snapshot")
        || text.contains("still commits as a completed snapshot")
    {
        return Err(format!("cancel/commit limitations drifted: {text}"));
    }
    if text.contains("is never committed as a completed snapshot") {
        return Err(format!("false never-committed claim remained: {text}"));
    }
    Ok(())
}

#[test]
fn refresh_limitations_contain_no_internal_issue_references() -> Result<(), String> {
    use crate::mcp::agent_facing_text_tests::assert_agent_text_has_no_internal_issue_or_adr_references;
    let session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
    let document = refresh_document(&session);
    let limitations = document
        .pointer("/limitations")
        .and_then(Value::as_array)
        .ok_or_else(|| "refresh document lost its limitations".to_string())?;
    let text = serde_json::to_string(limitations).map_err(|error| error.to_string())?;
    assert_agent_text_has_no_internal_issue_or_adr_references(&text)
}

#[test]
fn refresh_document_reports_failure_without_dropping_last_known_good() -> Result<(), String> {
    let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
    let failure = AttemptFailure::new(CODE_ANALYSIS_FAILED, "producer hiccup", "retry");
    session.last_failure = Some(failure);
    let document = refresh_document(&session);
    if document.pointer("/attempt/state").and_then(Value::as_str) != Some("failed") {
        return Err(format!("failed attempt state drifted: {document}"));
    }
    if document
        .pointer("/attempt/failure/code")
        .and_then(Value::as_str)
        != Some(CODE_ANALYSIS_FAILED)
    {
        return Err("failed attempt lost its typed failure".to_string());
    }
    if document.pointer("/last_known_good/snapshot_id").is_none() {
        return Err("a failed refresh must not drop the last-known-good snapshot".to_string());
    }
    if document.pointer("/snapshot/snapshot_id").is_none() {
        return Err("the committed snapshot summary must survive a later failure".to_string());
    }
    Ok(())
}

/// #17007: a failed later attempt must not present the retained snapshot as
/// the answer to the failed request; the stale marker sits on the fields an
/// agent reads first, on both the refresh and the status session surfaces.
#[test]
fn failed_attempt_marks_retained_snapshot_stale_on_refresh_and_status() -> Result<(), String> {
    let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
    let healthy = refresh_document(&session);
    if healthy.pointer("/snapshot/stale").is_some() || healthy.pointer("/scope/stale").is_some() {
        return Err(format!(
            "a healthy refresh must carry no stale marker: {healthy}"
        ));
    }
    session.last_failure = Some(AttemptFailure::new(CODE_ANALYSIS_FAILED, "hiccup", "retry"));
    session.last_failure_base = Some("no-such-base".to_string());
    let document = refresh_document(&session);
    for pointer in ["/snapshot", "/scope"] {
        let value = document.pointer(pointer).unwrap_or(&Value::Null);
        if value.is_null() && pointer == "/scope" {
            continue;
        }
        if value.get("stale") != Some(&json!(true))
            || value.get("freshness_state") != Some(&json!("stale_after_failed_attempt"))
            || value.get("retained_from") != Some(&json!("last_good"))
            || value.get("failed_request_base") != Some(&json!("no-such-base"))
        {
            return Err(format!("{pointer} lost its stale marker: {document}"));
        }
    }
    let status = session.session_document(&SessionProfile::built_in());
    if status.pointer("/last_completed_snapshot/stale") != Some(&json!(true)) {
        return Err(format!("status lost its stale marker: {status}"));
    }
    Ok(())
}

/// #5995: the refresh analyzes only the committed default-branch diff.
/// On a dirty tracked file it reports `no_scope` with zero findings
/// while `ripr check --worktree` and an LSP session both report the
/// finding — so the refresh result and the workspace status must carry
/// the producer's unanalyzed-working-tree fact as a typed scope
/// disclosure naming the `--worktree` route, and must stay silent on a
/// clean tracked tree. Without it, `no_scope` reads as all-clear.
#[test]
fn dirty_tree_refresh_and_status_disclose_the_committed_diff_scope() -> Result<(), String> {
    let mut dirty = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
    // The issue's shape verbatim: `no_scope` with every count zero.
    dirty.analysis_outcome = Some(AnalysisOutcome::new(
        AnalysisOutcomeKind::NoScope,
        Default::default(),
        AnalysisOutcomeCounts::default(),
        Vec::new(),
    )?);
    dirty.unanalyzed_working_tree = true;
    let snapshot = Snapshot::from_output(&dirty, Some("root:sha256:test")).map_err(|f| f.detail)?;
    assert!(
        snapshot.scope.uncommitted_edits,
        "the producer fact must bind onto the snapshot"
    );
    let session = WorkspaceSession {
        in_flight: false,
        last_good: Some(Arc::new(snapshot)),
        last_failure: None,
        last_failure_base: None,
        workspace_failure: None,
        repairs: std::collections::BTreeMap::new(),
        superseded_attempts: std::collections::BTreeMap::new(),
        desired_base: None,
        desired_source: RefreshSource::Committed,
        desired_source_defaulted: false,
        superseded_order: std::collections::VecDeque::new(),
        previous_good: None,
    };

    let refresh = refresh_document(&session);
    // The audit's silent-staleness case: an uncommitted edit the analysis
    // cannot see is a top-level `false`, with the worktree re-check named.
    if refresh["fresh_for_working_tree"] != json!(false)
        || refresh["verify"]["mcp"]["arguments"]["source"] != "worktree"
    {
        return Err(format!(
            "a dirty-tree committed refresh must say it is not fresh: {refresh}"
        ));
    }
    if refresh.pointer("/scope/analyzed").and_then(Value::as_str)
        != Some("committed default-branch diff")
    {
        return Err(format!(
            "refresh must disclose the analyzed scope: {refresh}"
        ));
    }
    if refresh
        .pointer("/scope/uncommitted_edits")
        .and_then(Value::as_str)
        != Some("outside this analysis")
    {
        return Err(format!(
            "refresh must disclose the excluded edits: {refresh}"
        ));
    }
    let note = refresh
        .pointer("/scope/note")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("scope disclosure must name the repair route: {refresh}"))?;
    if !note.contains("--worktree") {
        return Err(format!(
            "scope note must name `ripr check --worktree`: {note}"
        ));
    }

    let status = session.session_document(&SessionProfile::built_in());
    if status.pointer("/scope/analyzed").and_then(Value::as_str)
        != Some("committed default-branch diff")
    {
        return Err(format!("status must disclose the analyzed scope: {status}"));
    }
    if !status
        .pointer("/scope/note")
        .and_then(Value::as_str)
        .is_some_and(|note| note.contains("--worktree"))
    {
        return Err(format!(
            "status scope note must name the worktree route: {status}"
        ));
    }

    // A clean tracked tree carries no exclusion to disclose.
    let clean = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
    if !refresh_document(&clean)["scope"].is_null() {
        return Err("a clean tree must not invent a scope exclusion".to_string());
    }
    if !clean.session_document(&SessionProfile::built_in())["scope"].is_null() {
        return Err("a clean tree must not invent a scope exclusion".to_string());
    }

    // #5995 review: an untracked-only tree must not receive the bare
    // `--worktree` remedy — untracked files are invisible to it (#5258).
    // The disclosure names staging or an explicit diff instead.
    let mut untracked_only = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
    untracked_only.analysis_outcome = dirty.analysis_outcome.clone();
    untracked_only.unanalyzed_working_tree = true;
    untracked_only.untracked_working_tree_source_paths =
        vec!["src/new.rs".to_string(), "src/other_new.rs".to_string()];
    let untracked_snapshot =
        Snapshot::from_output(&untracked_only, Some("root:sha256:test")).map_err(|f| f.detail)?;
    let untracked_session = WorkspaceSession {
        in_flight: false,
        last_good: Some(Arc::new(untracked_snapshot)),
        last_failure: None,
        last_failure_base: None,
        workspace_failure: None,
        repairs: std::collections::BTreeMap::new(),
        superseded_attempts: std::collections::BTreeMap::new(),
        desired_base: None,
        desired_source: RefreshSource::Committed,
        desired_source_defaulted: false,
        superseded_order: std::collections::VecDeque::new(),
        previous_good: None,
    };
    let untracked_refresh = refresh_document(&untracked_session);
    let note = untracked_refresh
        .pointer("/scope/note")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("untracked disclosure must carry a note: {untracked_refresh}"))?;
    if !note.contains("staged and unstaged tracked edits only") {
        return Err(format!(
            "an untracked tree must bound the worktree remedy: {note}"
        ));
    }
    if !note.contains("stage them") {
        return Err(format!(
            "an untracked tree must name the staging remedy: {note}"
        ));
    }
    let files = untracked_refresh
        .pointer("/scope/untracked_edits/files")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("untracked disclosure must name the files: {untracked_refresh}"))?;
    if files.len() != 2 {
        return Err(format!(
            "the disclosure must name both untracked files: {files:?}"
        ));
    }
    if untracked_refresh
        .pointer("/scope/untracked_edits/total")
        .and_then(Value::as_u64)
        != Some(2)
    {
        return Err(format!(
            "untracked disclosure must carry the total: {untracked_refresh}"
        ));
    }

    Ok(())
}

/// #5995 review: the scope facts change what the served documents
/// disclose, so two otherwise identical snapshots with different
/// exclusions must not share a snapshot identity.
#[test]
fn snapshot_identity_distinguishes_excluded_edit_facts() -> Result<(), String> {
    let no_scope_outcome = AnalysisOutcome::new(
        AnalysisOutcomeKind::NoScope,
        Default::default(),
        AnalysisOutcomeCounts::default(),
        Vec::new(),
    )?;
    let mut clean = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
    clean.analysis_outcome = Some(no_scope_outcome.clone());
    let mut dirty = clean.clone();
    dirty.unanalyzed_working_tree = true;
    let clean_snapshot =
        Snapshot::from_output(&clean, Some("root:sha256:test")).map_err(|f| f.detail)?;
    let dirty_snapshot =
        Snapshot::from_output(&dirty, Some("root:sha256:test")).map_err(|f| f.detail)?;
    if clean_snapshot.snapshot_id == dirty_snapshot.snapshot_id {
        return Err(
            "two snapshots differing only in the excluded-edit facts must not share an id"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn portable_snapshot_identity_ignores_the_concrete_root() -> Result<(), String> {
    let first = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
    let second = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
    let one = Snapshot::from_output(&first, Some("root:sha256:one")).map_err(|f| f.detail)?;
    let two = Snapshot::from_output(&second, Some("root:sha256:two")).map_err(|f| f.detail)?;
    if one.snapshot_id != two.snapshot_id {
        return Err("equivalent roots must preserve one portable snapshot identity".to_string());
    }
    Ok(())
}

#[test]
fn related_test_totals_change_snapshot_identity_without_changing_rows() -> Result<(), String> {
    let mut before = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
    let mut finding = gaps::test_finding()?;
    finding.related_tests = vec![finding.related_tests[0].clone(); 8];
    finding.related_tests_matched_total = Some(12);
    before.findings.push(finding);
    let mut after = before.clone();
    after.findings[0].related_tests_matched_total = Some(13);
    let twelve = Snapshot::from_output(&before, Some("root:sha256:test")).map_err(|f| f.detail)?;
    let thirteen = Snapshot::from_output(&after, Some("root:sha256:test")).map_err(|f| f.detail)?;
    assert_eq!(twelve.items.len(), 1);
    assert_eq!(thirteen.items.len(), 1);
    assert_eq!(
        twelve.items[0].evidence_core["related_tests"],
        thirteen.items[0].evidence_core["related_tests"]
    );
    assert_eq!(
        twelve.items[0].evidence_bytes,
        thirteen.items[0].evidence_bytes
    );
    assert_ne!(
        twelve.items[0].evidence_sha256,
        thirteen.items[0].evidence_sha256
    );
    assert_ne!(twelve.snapshot_id, thirteen.snapshot_id);
    Ok(())
}

/// #7357: identical producer output captured under the committed and the
/// saved-worktree source must never share a snapshot identity, the
/// committed identity stays the unchanged pre-source payload, and a
/// worktree snapshot discloses its limits and refuses repair readiness.
#[test]
fn worktree_source_tags_identity_and_withholds_repair_claims() -> Result<(), String> {
    let mut equal = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
    equal.findings.push(gaps::test_finding()?);
    let committed = Snapshot::from_output(&equal, Some("root:sha256:test"))
        .map_err(|failure| failure.detail)?;
    let admission = super::super::repair_admission::SeamAdmission::withheld(
        &equal.findings,
        super::super::repair_admission::SEAM_WORKTREE_SOURCE,
        &worktree_card_withheld_detail("test: agreement not evaluated"),
    );
    let worktree = Snapshot::from_output_admitted(
        &equal,
        Some("root:sha256:test"),
        &admission,
        RefreshSource::Worktree,
    )
    .map_err(|failure| failure.detail)?;
    assert_eq!(worktree.source, RefreshSource::Worktree);
    assert_eq!(committed.source, RefreshSource::Committed);
    assert_eq!(committed.items.len(), worktree.items.len());
    assert_ne!(
        committed.snapshot_id, worktree.snapshot_id,
        "equal findings under different sources must not share an identity"
    );
    // The committed payload carries no source key, so existing committed
    // identities do not move.
    let outcome_digest = committed.outcome.semantic_digest()?;
    let expected = json!({
        "outcome_digest": outcome_digest,
        "items": committed.items.iter().map(|item| item.canonical_id.as_str()).collect::<Vec<_>>(),
        "evidence": committed.items.iter().map(|item| item.evidence_sha256.as_str()).collect::<Vec<_>>(),
        "scope": committed.scope.identity_key(),
    });
    let bytes = serde_json::to_vec(&expected).map_err(|error| error.to_string())?;
    assert_eq!(
        committed.snapshot_id,
        format!("snapshot:sha256:{}", sha256_hex(&bytes))
    );
    let scope = scope_disclosure(&worktree).ok_or("a worktree snapshot always discloses")?;
    assert_eq!(scope["consumed_source_commitment"], "not_established");
    assert_eq!(scope["repair_cards"], "withheld");
    assert_eq!(scope["uncommitted_edits"], "saved tracked edits included");
    assert!(
        scope["analyzed"]
            .as_str()
            .is_some_and(|analyzed| analyzed.starts_with("saved tracked-worktree diff"))
    );
    assert!(scope_disclosure(&committed).is_none());
    assert!(
        worktree
            .items
            .iter()
            .all(|item| !item.repair_readiness.ready
                && item.repair_readiness.ineligibility.is_some()),
        "no worktree item is repair ready"
    );
    assert!(worktree.card_producers.is_none());
    Ok(())
}

fn refusal_inputs(
    language: crate::domain::LanguageId,
    producer_head: Option<&str>,
    findings_digest: &[u8],
    inventory_digest: &[u8],
) -> Result<
    (
        crate::app::CheckOutput,
        crate::analysis::consumed_source::ConsumedRustSources,
        super::super::repair_card::SeamInventory,
    ),
    String,
> {
    let mut out = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
    let mut finding = crate::mcp::gaps::test_finding()?;
    finding.language = Some(language);
    out.findings = vec![finding];
    out.analyzed_revisions = producer_head.map(|head| crate::analysis::AnalyzedRevisions {
        head_commit: Some(head.to_string()),
        ..Default::default()
    });
    let mut findings = crate::analysis::consumed_source::ConsumedRustSources::default();
    findings.record(Path::new("src/lib.rs"), Some(findings_digest));
    let mut inventory_sources = crate::analysis::consumed_source::ConsumedRustSources::default();
    inventory_sources.record(Path::new("src/lib.rs"), Some(inventory_digest));
    let inventory = super::super::repair_card::SeamInventory {
        repository_head: "head-a".to_string(),
        candidate_seams: Vec::new(),
        completeness: Default::default(),
        config: crate::config::RiprConfig::default(),
        consumed_sources: inventory_sources,
    };
    Ok((out, findings, inventory))
}

/// #7357: the committed custody decision itself, with the agreement Ok so
/// the dirty-Rust rule is the only thing that can withhold.
#[test]
fn committed_refusal_dirty_rust_rule_is_isolated_from_the_agreement() -> Result<(), String> {
    use crate::domain::LanguageId::{Python, Rust};
    let reason = |language, head, dirty: Result<Vec<String>, String>| {
        let (out, findings, inventory) = refusal_inputs(language, head, b"a", b"a")?;
        Ok::<_, String>(committed_over_uncommitted_refusal(
            &out,
            &findings,
            &inventory,
            || dirty,
        ))
    };
    // Agreement Ok, a dirty Rust path: withheld by the dirty rule's own text.
    let dirty = reason(Rust, Some("head-a"), Ok(vec!["src/h.rs".to_string()]))?
        .ok_or("a dirty Rust path must withhold")?;
    if !dirty.contains("uncommitted Rust source or test files") || !dirty.contains("src/h.rs") {
        return Err(format!("unexpected dirty reason: {dirty}"));
    }
    // An unestablishable list fails closed.
    let failed = reason(Rust, Some("head-a"), Err("git failed".to_string()))?
        .ok_or("an unestablishable dirty list must withhold")?;
    if !failed.contains("could not be established")
        || committed_withheld_remedy(&failed).contains("Commit the uncommitted")
    {
        return Err(format!("unexpected probe-failure reason: {failed}"));
    }
    // Rust findings and no dirty path: no withholding.
    if reason(Rust, Some("head-a"), Ok(Vec::new()))?.is_some() {
        return Err("a clean Rust checkout must not withhold".to_string());
    }
    // An unobserved producer head is not compared.
    if reason(Rust, None, Ok(Vec::new()))?.is_some() {
        return Err("an unobserved head is not a mismatch".to_string());
    }
    // A producer head that differs from the inventory's withholds.
    let moved =
        reason(Rust, Some("head-b"), Ok(Vec::new()))?.ok_or("a moved head must withhold")?;
    if moved != COMMITTED_HEAD_MOVED_REASON
        || committed_withheld_remedy(&moved).contains("Commit the uncommitted")
    {
        return Err(format!("the head remedy must be a plain refresh: {moved}"));
    }
    // Non-Rust findings never consult the dirty list.
    let (out, findings, inventory) = refusal_inputs(Python, Some("head-a"), b"a", b"a")?;
    let consulted = std::cell::Cell::new(false);
    let python = committed_over_uncommitted_refusal(&out, &findings, &inventory, || {
        consulted.set(true);
        Ok(vec!["src/h.rs".to_string()])
    });
    if python.is_some() || consulted.get() {
        return Err("non-Rust findings must not consult the dirty-Rust list".to_string());
    }
    // No findings never consult it either.
    let (mut out, findings, inventory) = refusal_inputs(Rust, Some("head-a"), b"a", b"a")?;
    out.findings.clear();
    let none = committed_over_uncommitted_refusal(&out, &findings, &inventory, || {
        consulted.set(true);
        Ok(vec!["src/h.rs".to_string()])
    });
    if none.is_some() || consulted.get() {
        return Err("no findings must not consult the dirty-Rust list".to_string());
    }
    // The agreement still names a moved consumed path first.
    let (out, findings, inventory) = refusal_inputs(Rust, Some("head-a"), b"a", b"b")?;
    let moved_path =
        committed_over_uncommitted_refusal(&out, &findings, &inventory, || Ok(Vec::new()))
            .ok_or("a moved consumed path must withhold")?;
    if !moved_path.contains("src/lib.rs") || !moved_path.contains("changed between") {
        return Err(format!("the owner must name the moved path: {moved_path}"));
    }
    Ok(())
}

/// #7357: an established consumed-source commitment is load-bearing
/// snapshot identity; absent, the payload is the unchanged worktree one.
#[test]
fn established_custody_commitment_is_load_bearing_snapshot_identity() -> Result<(), String> {
    let mut equal = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
    equal.findings.push(gaps::test_finding()?);
    let snapshot = Snapshot::from_output(&equal, Some("root:sha256:test"))
        .map_err(|failure| failure.detail)?;
    let id = |commitment: Option<&str>| {
        snapshot_identity(
            &snapshot.outcome,
            &snapshot.items,
            &snapshot.withheld,
            &snapshot.scope,
            RefreshSource::Worktree,
            commitment,
        )
    };
    let none = id(None)?;
    let one = id(Some("sha256:one"))?;
    let two = id(Some("sha256:two"))?;
    assert_ne!(none, one, "an established commitment must move identity");
    assert_ne!(one, two, "different commitments must not share identity");
    assert_eq!(one, id(Some("sha256:one"))?, "identity is deterministic");
    Ok(())
}

#[test]
fn portable_snapshot_identity_survives_distinct_absolute_checkouts() -> Result<(), String> {
    // #5254 item 6: the same finding content committed from two checkouts
    // at different absolute roots must share one snapshot identity, since
    // every served file renders root-relative. Absolute host paths in
    // evidence would fork the identity per checkout. Host-native roots
    // (no filesystem touch) so the pin holds on every host.
    let one_root = std::env::temp_dir().join("ripr-portable-one");
    let two_root = std::env::temp_dir().join("ripr-portable-two");
    let mut first = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
    first.root = one_root.clone();
    let mut first_finding = gaps::test_finding()?;
    first_finding.probe.location.file = one_root.join("src/lib.rs");
    first_finding.related_tests[0].file = one_root.join("tests/checkout.rs");
    first.findings.push(first_finding);

    let mut second = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
    second.root = two_root.clone();
    let mut second_finding = gaps::test_finding()?;
    second_finding.probe.location.file = two_root.join("src/lib.rs");
    second_finding.related_tests[0].file = two_root.join("tests/checkout.rs");
    second.findings.push(second_finding);

    let one = Snapshot::from_output(&first, Some("root:sha256:test")).map_err(|f| f.detail)?;
    let two = Snapshot::from_output(&second, Some("root:sha256:test")).map_err(|f| f.detail)?;
    if one.snapshot_id != two.snapshot_id {
        return Err(format!(
            "distinct checkouts must share one portable snapshot identity: {} vs {}",
            one.snapshot_id, two.snapshot_id
        ));
    }
    Ok(())
}

#[test]
fn snapshot_identity_binds_same_length_evidence_with_the_original_digest() -> Result<(), String> {
    let mut before = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
    let mut finding = gaps::test_finding()?;
    finding.recommended_next_step = Some("assert boundary a".to_string());
    before.findings.push(finding);
    let before_snapshot =
        Snapshot::from_output(&before, Some("root:sha256:test")).map_err(|f| f.detail)?;

    let mut after = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
    let mut finding = gaps::test_finding()?;
    finding.recommended_next_step = Some("assert boundary b".to_string());
    after.findings.push(finding);
    let after_snapshot =
        Snapshot::from_output(&after, Some("root:sha256:test")).map_err(|f| f.detail)?;

    let before_id = before_snapshot.snapshot_id.clone();
    let after_id = after_snapshot.snapshot_id.clone();
    let mut lengths = Vec::new();
    for snapshot in [before_snapshot, after_snapshot] {
        assert_eq!(
            snapshot.items.len(),
            1,
            "the snapshot must contain evidence"
        );
        let mut original_items = snapshot
            .findings
            .iter()
            // Same root the `output()` shell commits with, so the
            // re-projection reproduces the committed bytes exactly.
            .map(|finding| GapItem::from_finding(finding, Path::new(".")))
            .collect::<Result<Vec<_>, _>>()?;
        for item in &mut original_items {
            let bytes = serde_json::to_vec(&item.evidence_core).map_err(|e| e.to_string())?;
            item.evidence_bytes = bytes.len();
            item.evidence_sha256 = sha256_hex(&bytes);
            lengths.push(bytes.len());
        }
        let original_id = snapshot_identity(
            &snapshot.outcome,
            &original_items,
            &snapshot.withheld,
            &snapshot.scope,
            RefreshSource::Committed,
            None,
        )?;
        assert_eq!(snapshot.snapshot_id, original_id.as_str());

        let session = WorkspaceSession {
            in_flight: false,
            last_good: Some(Arc::new(snapshot)),
            last_failure: None,
            last_failure_base: None,
            workspace_failure: None,
            repairs: std::collections::BTreeMap::new(),
            superseded_attempts: std::collections::BTreeMap::new(),
            desired_base: None,
            desired_source: RefreshSource::Committed,
            desired_source_defaulted: false,
            superseded_order: std::collections::VecDeque::new(),
            previous_good: None,
        };
        let item = original_items
            .first()
            .ok_or_else(|| "the original item oracle must not be empty".to_string())?;
        let document = session
            .get_gap(&item.canonical_id, Some(original_id.as_str()))
            .map_err(|f| f.detail)?;
        assert_eq!(document, item.document(original_id.as_str()));
    }
    assert_eq!(lengths.len(), 2);
    assert_eq!(
        lengths[0], lengths[1],
        "the changed evidence has equal length"
    );
    assert_ne!(before_id, after_id);
    Ok(())
}

#[test]
fn reserved_failure_vocabulary_stays_named() -> Result<(), String> {
    for code in RESERVED_FAILURE_CODES {
        if code.is_empty() || code.contains(' ') {
            return Err(format!("reserved code is not a wire token: {code}"));
        }
    }
    Ok(())
}

/// #9190: an explicit-base committed refresh names the analyzed base in
/// `scope` even when the worktree is clean.
#[test]
fn explicit_base_scope_disclosure_on_clean_committed_snapshot() -> Result<(), String> {
    let mut snapshot = Snapshot::from_output(
        &output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?,
        Some("root:sha256:test"),
    )
    .map_err(|failure| failure.detail)?;
    assert!(scope_disclosure(&snapshot).is_none());
    snapshot.base = Some("trunk".to_string());
    let disclosure = scope_disclosure(&snapshot).ok_or("explicit base must disclose")?;
    assert_eq!(disclosure.get("analyzed_base"), Some(&json!("trunk")));
    assert_eq!(
        disclosure.get("uncommitted_edits"),
        Some(&json!("outside this analysis"))
    );
    Ok(())
}

/// #7467 review: gitignored exclusions ride the snapshot identity and
/// are disclosed even when no tracked or untracked edit exists.
#[test]
fn ignored_only_exclusions_change_identity_and_are_disclosed() -> Result<(), String> {
    let snap = |paths: &[&str]| -> Result<Snapshot, String> {
        let mut out = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
        out.ignored_working_tree_source_paths = paths.iter().map(|p| p.to_string()).collect();
        Snapshot::from_output(&out, Some("root:sha256:test")).map_err(|f| f.detail)
    };
    let a = snap(&["src/gen_a.rs"])?;
    let b = snap(&["src/gen_b.rs"])?;
    let a2 = snap(&["src/gen_a.rs"])?;
    let none = snap(&[])?;
    assert_ne!(a.snapshot_id, b.snapshot_id, "different ignored sets");
    assert_eq!(
        a.snapshot_id, a2.snapshot_id,
        "identical sets keep identity"
    );
    assert_ne!(a.snapshot_id, none.snapshot_id);
    assert!(scope_disclosure(&none).is_none());
    let disclosure = scope_disclosure(&a).ok_or("ignored-only must disclose")?;
    let text = disclosure.to_string();
    assert!(text.contains("src/gen_a.rs"), "{text}");
    assert!(text.contains("not analyzed"), "{text}");
    assert!(text.contains("git add -f"), "{text}");
    // Dirty + untracked + ignored keeps both exclusions disclosed.
    let mut out = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
    out.unanalyzed_working_tree = true;
    out.untracked_working_tree_source_paths = vec!["src/new.rs".to_string()];
    out.ignored_working_tree_source_paths = vec!["src/gen_a.rs".to_string()];
    let both = Snapshot::from_output(&out, Some("root:sha256:test")).map_err(|f| f.detail)?;
    let both = scope_disclosure(&both).ok_or("dirty must disclose")?;
    assert!(both.pointer("/untracked_edits/files").is_some(), "{both}");
    assert_eq!(
        both.pointer("/ignored_edits/total"),
        Some(&json!(1)),
        "{both}"
    );
    out.untracked_working_tree_source_paths.clear();
    let dirty = Snapshot::from_output(&out, Some("root:sha256:test")).map_err(|f| f.detail)?;
    let dirty = scope_disclosure(&dirty).ok_or("dirty must disclose")?;
    assert_eq!(
        dirty.pointer("/ignored_edits/total"),
        Some(&json!(1)),
        "{dirty}"
    );
    Ok(())
}

/// #11213: an empty committed snapshot says why and what to pass; a
/// populated or complete-clean one invents no hint.
#[test]
fn refresh_document_explains_an_empty_scope() -> Result<(), String> {
    for kind in [
        AnalysisOutcomeKind::NoScope,
        AnalysisOutcomeKind::NoChangedLines,
        AnalysisOutcomeKind::NoBehavioralCandidates,
    ] {
        let counts = if kind == AnalysisOutcomeKind::NoBehavioralCandidates {
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 2,
                ..Default::default()
            }
        } else {
            AnalysisOutcomeCounts::default()
        };
        let mut empty = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
        empty.analysis_outcome = Some(AnalysisOutcome::new(
            kind,
            Default::default(),
            counts,
            Vec::new(),
        )?);
        let snapshot = Snapshot::from_output(&empty, Some("root:sha256:test"))
            .map_err(|failure| failure.detail)?;
        let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        session.last_good = Some(Arc::new(snapshot));
        let document = refresh_document(&session);
        let hint = document
            .get("empty_scope_hint")
            .ok_or_else(|| format!("{kind:?} must carry a hint: {document}"))?;
        let text = hint.to_string();
        if !text.contains("default base")
            || !text.contains("\\\"base\\\"")
            || !text.contains("worktree")
        {
            return Err(format!("hint must name why, base and source: {text}"));
        }
        // #13096: the primary snapshot fields disclose the empty scope.
        if document["snapshot"]["analysis_status"] != json!("not_analyzed")
            || document["snapshot"]["clean"] != json!(false)
        {
            return Err(format!(
                "{kind:?} snapshot must say not_analyzed and not clean: {document}"
            ));
        }
        let default_why = document["empty_scope_hint"]["why"].to_string();
        if (kind == AnalysisOutcomeKind::NoBehavioralCandidates)
            == default_why.contains("the diff is empty")
        {
            return Err(format!("why must match the outcome kind: {default_why}"));
        }
        // #13096: the last-commit retry is named only for the kinds whose
        // default base resolved to the analyzed commit.
        let last_commit = document["empty_scope_hint"].get("pass_base_last_commit");
        let expected = (kind != AnalysisOutcomeKind::NoBehavioralCandidates)
            .then(|| json!(AnalysisOutcomeKind::EMPTY_SCOPE_MCP_LAST_COMMIT_RETRY_ROUTE));
        if last_commit != expected.as_ref()
            || last_commit.is_some_and(|route| !route.to_string().contains("HEAD~1"))
        {
            return Err(format!("{kind:?} last-commit retry mismatch: {document}"));
        }
        // #13273: a later request names a newer base and fails; the
        // retained snapshot still analyzed the default base, so its hint
        // must keep saying so. This is the removal control: deriving the
        // sentence from `session.desired_base` again names `origin/main`
        // here and fails this assertion.
        session.desired_base = Some("origin/main".to_string());
        session.last_failure = Some(AttemptFailure::new(
            CODE_CONFIG_INVALID,
            "the workspace configuration could not be loaded: malformed ripr.toml",
            "fix ripr.toml and retry ripr_refresh",
        ));
        let retained = refresh_document(&session);
        let retained_why = retained["empty_scope_hint"]["why"].to_string();
        if retained_why.contains("origin/main") || !retained_why.contains("default base") {
            return Err(format!(
                "retained default-base snapshot inherited the failed request's base: {retained_why}"
            ));
        }
        // The failed request stays honest about what IT asked for and why
        // it failed; only the retained snapshot's explanation is
        // snapshot-first.
        if retained.get("requested_base") != Some(&json!("origin/main")) {
            return Err(format!(
                "the failed request's requested_base must stay named: {retained}"
            ));
        }
        if retained.pointer("/attempt/state") != Some(&json!("failed"))
            || retained.pointer("/attempt/failure/code") != Some(&json!(CODE_CONFIG_INVALID))
        {
            return Err(format!(
                "the typed attempt failure must survive untouched: {retained}"
            ));
        }
        // #13196: the post-edit re-check follows the retained snapshot's
        // base, never a later request's.
        // Retained default-base snapshot (`base: None`) keeps the base-less
        // route even though a later (failed) request named a base.
        let retained_none = retained["verify"]["mcp"]["arguments"].clone();
        if retained_none != json!({ "source": "worktree" }) {
            return Err(format!(
                "retained default-base snapshot inherited the request base: {retained_none}"
            ));
        }
        // Retained explicit-base snapshot keeps its own base in every
        // snapshot-derived surface: the hint's cause sentence and the
        // verify route, never the later request's.
        let snapshot = session
            .last_good
            .as_mut()
            .and_then(Arc::get_mut)
            .ok_or("snapshot should be uniquely owned in the test")?;
        snapshot.base = Some("snapshot-base".to_string());
        let named = refresh_document(&session);
        let named_why = named["empty_scope_hint"]["why"].to_string();
        if !named_why.contains("snapshot-base") || named_why.contains("origin/main") {
            return Err(format!(
                "retained explicit-base snapshot must explain its own base: {named_why}"
            ));
        }
        // A snapshot analyzed against an explicit base never offers the
        // default-base last-commit retry.
        if named["empty_scope_hint"]
            .get("pass_base_last_commit")
            .is_some()
        {
            return Err(format!("explicit-base hint offered HEAD~1: {named}"));
        }
        let retained_some = named["verify"]["mcp"]["arguments"].clone();
        if retained_some != json!({ "source": "worktree", "base": "snapshot-base" }) {
            return Err(format!(
                "retained snapshot base was replaced: {retained_some}"
            ));
        }
        // No last-good snapshot: no hint at all, even with a desired base
        // pending. With the failed attempt still recorded there is nothing
        // to re-check, so no verify route either (#17486); without the
        // failure the route falls back to the request's base.
        let snapshot_slot = session.last_good.take();
        let no_snapshot_doc = refresh_document(&session);
        if no_snapshot_doc.get("empty_scope_hint").is_some() {
            return Err(format!(
                "no last-good snapshot must yield no hint: {no_snapshot_doc}"
            ));
        }
        if no_snapshot_doc.get("verify").is_some() {
            return Err(format!(
                "a failed attempt with no snapshot must offer no verify route: {no_snapshot_doc}"
            ));
        }
        let failure_slot = session.last_failure.take();
        let pending_doc = refresh_document(&session);
        let no_snapshot = pending_doc["verify"]["mcp"]["arguments"].clone();
        if no_snapshot != json!({ "source": "worktree", "base": "origin/main" }) {
            return Err(format!(
                "no-snapshot fallback lost the request base: {no_snapshot}"
            ));
        }
        session.last_failure = failure_slot;
        session.last_good = snapshot_slot;
        session.last_failure = None;
        if let Some(snapshot) = session.last_good.as_mut().and_then(Arc::get_mut) {
            snapshot.base = None;
        }
    }
    for (kind, findings) in [
        (AnalysisOutcomeKind::CompleteNoFindings, 0),
        (AnalysisOutcomeKind::CompleteWithFindings, 1),
    ] {
        let document = refresh_document(&session_with(kind, findings)?);
        if document["snapshot"].get("analysis_status").is_some() {
            return Err(format!(
                "{kind:?} must not carry analysis_status: {document}"
            ));
        }
        if document.get("empty_scope_hint").is_some() {
            return Err(format!("{kind:?} must not carry a hint: {document}"));
        }
    }
    // #13096 worktree leg: a worktree-source empty-scope snapshot gets
    // the same source-neutral primary fields, but never the
    // committed-specific hint (its base/source retry wording describes
    // a committed capture).
    let mut empty = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
    empty.analysis_outcome = Some(AnalysisOutcome::new(
        AnalysisOutcomeKind::NoScope,
        Default::default(),
        Default::default(),
        Vec::new(),
    )?);
    let mut worktree = Snapshot::from_output(&empty, Some("root:sha256:test"))
        .map_err(|failure| failure.detail)?;
    worktree.source = RefreshSource::Worktree;
    let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
    session.last_good = Some(Arc::new(worktree));
    let document = refresh_document(&session);
    if document["snapshot"]["analysis_status"] != json!("not_analyzed")
        || document["snapshot"]["clean"] != json!(false)
    {
        return Err(format!(
            "worktree empty-scope snapshot must say not_analyzed and not clean: {document}"
        ));
    }
    if document.get("empty_scope_hint").is_some() {
        return Err(format!(
            "worktree snapshot must not carry the committed hint: {document}"
        ));
    }
    Ok(())
}

/// #13096 worktree leg: a worktree snapshot whose saved diff changed
/// files but held no behavior candidate names the base retry. Controls:
/// the same snapshot from a committed source, the other empty-scope
/// kinds, and a snapshot with findings carry no such hint.
#[test]
fn worktree_tests_only_snapshot_names_the_base_retry() -> Result<(), String> {
    let snapshot_for = |kind: AnalysisOutcomeKind,
                        changed_files: u64,
                        source: RefreshSource,
                        base: Option<&str>|
     -> Result<WorkspaceSession, String> {
        let mut empty = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
        empty.analysis_outcome = Some(AnalysisOutcome::new(
            kind,
            Default::default(),
            AnalysisOutcomeCounts {
                changed_file_count: changed_files,
                changed_line_count: changed_files * 2,
                ..Default::default()
            },
            Vec::new(),
        )?);
        let mut snapshot = Snapshot::from_output(&empty, Some("root:sha256:test"))
            .map_err(|failure| failure.detail)?;
        snapshot.source = source;
        snapshot.base = base.map(str::to_string);
        let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        session.last_good = Some(Arc::new(snapshot));
        Ok(session)
    };
    let tests_only = refresh_document(&snapshot_for(
        AnalysisOutcomeKind::NoBehavioralCandidates,
        1,
        RefreshSource::Worktree,
        None,
    )?);
    assert_eq!(
        tests_only["worktree_base_hint"]["pass_base"],
        json!(AnalysisOutcomeKind::EMPTY_SCOPE_MCP_WORKTREE_BASE_RETRY_ROUTE),
        "{tests_only}"
    );
    let why = tests_only["worktree_base_hint"]["why"].to_string();
    assert!(
        why.contains("changed lines but none holds a behavior candidate"),
        "{why}"
    );
    assert!(tests_only.get("empty_scope_hint").is_none(), "{tests_only}");
    let named = refresh_document(&snapshot_for(
        AnalysisOutcomeKind::NoBehavioralCandidates,
        1,
        RefreshSource::Worktree,
        Some("main"),
    )?);
    assert!(
        named["worktree_base_hint"]["why"]
            .to_string()
            .contains("the saved diff against requested base `main`"),
        "{named}"
    );
    for (kind, changed_files, source) in [
        (
            AnalysisOutcomeKind::NoBehavioralCandidates,
            1,
            RefreshSource::Committed,
        ),
        (AnalysisOutcomeKind::NoScope, 0, RefreshSource::Worktree),
        (
            AnalysisOutcomeKind::NoChangedLines,
            0,
            RefreshSource::Worktree,
        ),
    ] {
        let document = refresh_document(&snapshot_for(kind, changed_files, source, None)?);
        assert!(
            document.get("worktree_base_hint").is_none(),
            "{kind:?} {changed_files} {source:?}: {document}"
        );
    }
    let mut with_findings = session_with(AnalysisOutcomeKind::CompleteWithFindings, 1)?;
    if let Some(snapshot) = with_findings.last_good.as_mut().and_then(Arc::get_mut) {
        snapshot.source = RefreshSource::Worktree;
    }
    assert!(
        refresh_document(&with_findings)
            .get("worktree_base_hint")
            .is_none()
    );
    Ok(())
}

/// #16977: a committed `no_scope` snapshot whose diff only deleted files
/// names the deletion as the cause and offers no base retry, which cannot
/// make deleted code analyzable. Controls: the same snapshot with nothing
/// deleted keeps the base retry, and a deletion beside a changed file
/// (`no_changed_lines`) keeps today's hint.
#[test]
fn deletion_only_snapshot_hint_names_the_deleted_files_not_a_base_retry() -> Result<(), String> {
    let session_for = |kind: AnalysisOutcomeKind,
                       changed_files: u64,
                       deleted: &[&str],
                       other_sections: bool,
                       base: Option<&str>|
     -> Result<WorkspaceSession, String> {
        let mut empty = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
        let mut outcome = AnalysisOutcome::new(
            kind,
            Default::default(),
            AnalysisOutcomeCounts {
                changed_file_count: changed_files,
                ..Default::default()
            },
            Vec::new(),
        )?;
        let mut index = crate::analysis_outcome::ChangedLineIndex::default();
        for path in deleted {
            index.record_deleted((*path).to_string());
        }
        if other_sections {
            index.record_other_file_sections();
        }
        outcome.changed_lines = Some(index);
        empty.analysis_outcome = Some(outcome);
        let mut snapshot = Snapshot::from_output(&empty, Some("root:sha256:test"))
            .map_err(|failure| failure.detail)?;
        snapshot.base = base.map(str::to_string);
        let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        session.last_good = Some(Arc::new(snapshot));
        Ok(session)
    };

    for base in [Some("main"), None] {
        let document = refresh_document(&session_for(
            AnalysisOutcomeKind::NoScope,
            0,
            &["calc.py"],
            false,
            base,
        )?);
        let hint = document.get("empty_scope_hint").ok_or_else(|| {
            format!("{base:?}: deletion-only snapshot must carry a hint: {document}")
        })?;
        let why = hint["why"].as_str().unwrap_or_default();
        if !why.contains("only deleted files")
            || !why.contains("diff deleted 1 file(s) (calc.py)")
            || !why.contains("not an all-clear")
        {
            return Err(format!("{base:?}: why must name the deletion: {why}"));
        }
        if base.is_some_and(|base| !why.contains(&format!("requested base `{base}`"))) {
            return Err(format!("{base:?}: why must name the analyzed base: {why}"));
        }
        if hint.get("pass_base").is_some() || hint.get("pass_base_last_commit").is_some() {
            return Err(format!(
                "{base:?}: deletion-only hint offered a base retry: {hint}"
            ));
        }
        assert_eq!(hint["deleted_file_count"], json!(1), "{hint}");
        assert_eq!(
            hint["pass_source"],
            json!(AnalysisOutcomeKind::EMPTY_SCOPE_MCP_SOURCE_RETRY_ROUTE),
            "{hint}"
        );
        // The primary fields still say nothing was analyzed.
        assert_eq!(
            document["snapshot"]["analysis_status"],
            json!("not_analyzed")
        );
        assert_eq!(document["snapshot"]["clean"], json!(false));
    }

    // Control: nothing deleted keeps the base retry.
    let plain = refresh_document(&session_for(
        AnalysisOutcomeKind::NoScope,
        0,
        &[],
        false,
        Some("main"),
    )?);
    assert_eq!(
        plain["empty_scope_hint"]["pass_base"],
        json!(AnalysisOutcomeKind::EMPTY_SCOPE_MCP_BASE_RETRY_ROUTE),
        "{plain}"
    );
    assert!(
        plain["empty_scope_hint"]
            .get("deleted_file_count")
            .is_none(),
        "{plain}"
    );

    // Control: a deletion beside a changed file is not deletion-only.
    let mixed = refresh_document(&session_for(
        AnalysisOutcomeKind::NoChangedLines,
        1,
        &["calc.py"],
        false,
        Some("main"),
    )?);
    assert_eq!(
        mixed["empty_scope_hint"]["pass_base"],
        json!(AnalysisOutcomeKind::EMPTY_SCOPE_MCP_BASE_RETRY_ROUTE),
        "{mixed}"
    );
    assert!(
        mixed["empty_scope_hint"]
            .get("deleted_file_count")
            .is_none(),
        "{mixed}"
    );

    // Control: a deletion beside a file section ripr reads no line of (an
    // empty added file, a submodule bump) is still `no_scope` with zero
    // changed files, but not deletion-only, so it keeps the base retry.
    let beside_empty_add = refresh_document(&session_for(
        AnalysisOutcomeKind::NoScope,
        0,
        &["calc.py"],
        true,
        Some("main"),
    )?);
    assert_eq!(
        beside_empty_add["empty_scope_hint"]["pass_base"],
        json!(AnalysisOutcomeKind::EMPTY_SCOPE_MCP_BASE_RETRY_ROUTE),
        "{beside_empty_add}"
    );
    assert!(
        beside_empty_add["empty_scope_hint"]
            .get("deleted_file_count")
            .is_none(),
        "{beside_empty_add}"
    );
    Ok(())
}

/// #13096: the `ripr_workspace_status` session block must not present a
/// zero-item empty-scope snapshot as a bare `finding_count: 0`.
#[test]
fn session_last_completed_snapshot_says_not_analyzed_for_an_empty_scope() -> Result<(), String> {
    for kind in [
        AnalysisOutcomeKind::NoScope,
        AnalysisOutcomeKind::NoChangedLines,
        AnalysisOutcomeKind::NoBehavioralCandidates,
    ] {
        let counts = if kind == AnalysisOutcomeKind::NoBehavioralCandidates {
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: 2,
                ..Default::default()
            }
        } else {
            AnalysisOutcomeCounts::default()
        };
        let mut empty = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
        empty.analysis_outcome = Some(AnalysisOutcome::new(
            kind,
            Default::default(),
            counts,
            Vec::new(),
        )?);
        let snapshot = Snapshot::from_output(&empty, Some("root:sha256:test"))
            .map_err(|failure| failure.detail)?;
        let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
        session.last_good = Some(Arc::new(snapshot));
        // Fixture construction: the retained snapshot is the zero-item
        // committed empty-scope kind under test.
        let retained = session.last_good.as_ref().ok_or("snapshot retained")?;
        if retained.outcome.kind != kind || !retained.items.is_empty() {
            return Err(format!("fixture must be an empty {kind:?} snapshot"));
        }
        let document = session.session_document(&SessionProfile::built_in());
        let completed = &document["last_completed_snapshot"];
        if completed["analysis_status"] != json!("not_analyzed")
            || completed["clean"] != json!(false)
            || completed["finding_count"] != json!(0)
        {
            return Err(format!(
                "{kind:?} status must say not_analyzed: {completed}"
            ));
        }
    }
    // Complete-clean zero findings is a real analysis: no disclosure.
    let clean = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?
        .session_document(&SessionProfile::built_in());
    let completed = &clean["last_completed_snapshot"];
    if completed["outcome_kind"] != json!("complete_no_findings")
        || completed.get("analysis_status").is_some()
        || completed.get("clean").is_some()
    {
        return Err(format!("complete-clean must stay undisclosed: {completed}"));
    }
    // #13096 worktree leg: the same empty scope captured from the
    // worktree is disclosed in the status block too.
    let mut empty = output(AnalysisOutcomeKind::CompleteNoFindings, 0, Vec::new())?;
    empty.analysis_outcome = Some(AnalysisOutcome::new(
        AnalysisOutcomeKind::NoScope,
        Default::default(),
        Default::default(),
        Vec::new(),
    )?);
    let mut worktree = Snapshot::from_output(&empty, Some("root:sha256:test"))
        .map_err(|failure| failure.detail)?;
    worktree.source = RefreshSource::Worktree;
    let mut session = session_with(AnalysisOutcomeKind::CompleteNoFindings, 0)?;
    session.last_good = Some(Arc::new(worktree));
    let document = session.session_document(&SessionProfile::built_in());
    let completed = &document["last_completed_snapshot"];
    if completed["analysis_status"] != json!("not_analyzed")
        || completed["clean"] != json!(false)
        || completed["finding_count"] != json!(0)
    {
        return Err(format!(
            "worktree empty-scope status must say not_analyzed: {completed}"
        ));
    }
    Ok(())
}

#[test]
fn failure_detail_bound_is_exact_character_counted_and_marks_truncation() {
    let exact = "x".repeat(MAX_FAILURE_DETAIL_CHARS);
    assert_eq!(bounded_detail(exact.clone()), exact);
    let over = "x".repeat(MAX_FAILURE_DETAIL_CHARS + 1);
    let truncated = bounded_detail(over);
    assert_eq!(
        truncated,
        format!("{}…", "x".repeat(MAX_FAILURE_DETAIL_CHARS))
    );
    // The bound counts characters, not bytes: a multibyte detail at the
    // character limit is whole, and one more character truncates cleanly.
    let wide = "é".repeat(MAX_FAILURE_DETAIL_CHARS);
    assert_eq!(bounded_detail(wide.clone()), wide);
    let wide_over = bounded_detail("é".repeat(MAX_FAILURE_DETAIL_CHARS + 1));
    assert_eq!(wide_over.chars().count(), MAX_FAILURE_DETAIL_CHARS + 1);
    assert!(wide_over.ends_with('…'));
    assert!(wide_over.starts_with(&wide));
}

#[test]
fn failure_recovery_bound_is_exact_byte_counted_and_never_truncated() {
    let exact = "r".repeat(MAX_FAILURE_RECOVERY_BYTES);
    assert_eq!(bounded_recovery(exact.clone()), exact);
    assert_eq!(
        bounded_recovery("r".repeat(MAX_FAILURE_RECOVERY_BYTES + 1)),
        RECOVERY_TOO_LONG
    );
    // Bytes, not characters: 2049 two-byte characters are 4098 bytes.
    assert_eq!(
        bounded_recovery("é".repeat(MAX_FAILURE_RECOVERY_BYTES / 2 + 1)),
        RECOVERY_TOO_LONG
    );
    let kept = "é".repeat(MAX_FAILURE_RECOVERY_BYTES / 2);
    assert_eq!(bounded_recovery(kept.clone()), kept);
    // The constructor applies both bounds and the value block carries the
    // typed code, the bounded text and the (default empty) data object.
    let failure = AttemptFailure::new(
        CODE_ANALYSIS_FAILED,
        "d".repeat(MAX_FAILURE_DETAIL_CHARS + 1),
        "r".repeat(MAX_FAILURE_RECOVERY_BYTES + 1),
    );
    let value = failure.value();
    assert_eq!(value["code"], CODE_ANALYSIS_FAILED);
    assert_eq!(value["recovery"], RECOVERY_TOO_LONG);
    assert_eq!(value["data"], json!({}));
    assert!(
        value["detail"]
            .as_str()
            .is_some_and(|detail| detail.ends_with('…'))
    );
    let with_data = failure.with_data(json!({"current_snapshot_id": "snapshot:x"}));
    assert_eq!(
        with_data.value()["data"]["current_snapshot_id"],
        "snapshot:x"
    );
}

#[test]
fn available_root_serves_the_resolved_root_and_names_a_restart_otherwise() -> Result<(), String> {
    // A root that does not exist resolves unavailable with `root_missing`.
    let (status, resolved) = crate::workspace_status::WorkspaceStatus::resolve_with_root(Some(
        PathBuf::from("target/ripr-17445-no-such-root/nested"),
    ));
    if resolved.is_some() {
        return Err("a missing explicit root must not resolve".to_string());
    }
    let root = PathBuf::from("resolved-root");
    assert_eq!(available_root(Some(&root), &status), Ok(root.as_path()));
    let Err(failure) = available_root(None, &status) else {
        return Err("an unresolved root must not yield a path".to_string());
    };
    assert_eq!(failure.code, CODE_WORKSPACE_UNAVAILABLE);
    // #17445: the reply names the startup cause and its next step, not only
    // that the root is unusable; the code rides `data` for clients.
    assert_eq!(failure.data["root_error_code"], json!("root_missing"));
    assert!(
        failure
            .detail
            .contains("the configured root does not exist")
            && failure.detail.contains("check the path for typos"),
        "{}",
        failure.detail
    );
    assert!(
        failure
            .recovery
            .contains("restart the server with `ripr mcp --stdio --root <repository>`"),
        "{}",
        failure.recovery
    );
    Ok(())
}

#[test]
fn document_byte_measure_counts_compact_utf8_bytes() -> Result<(), String> {
    let value = json!({"a": "é"});
    // `{"a":"é"}` is nine characters and ten bytes: the wire cap is bytes.
    assert_eq!(document_bytes(&value).map_err(|f| f.detail)?, 10);
    assert_eq!(
        document_bytes(&value).map_err(|f| f.detail)?,
        value.to_string().len()
    );
    Ok(())
}

#[test]
fn bounded_document_admits_exactly_the_wire_cap_and_refuses_one_byte_more() -> Result<(), String> {
    let cap = crate::mcp::MAX_RESPONSE_BYTES;
    // `{"k":""}` is eight bytes of framing around the padded value.
    let at_cap = json!({"k": "x".repeat(cap - 8)});
    assert_eq!(document_bytes(&at_cap).map_err(|f| f.detail)?, cap);
    assert_eq!(
        bounded_document(at_cap.clone(), "unused").map_err(|f| f.detail)?,
        at_cap
    );
    let over = json!({"k": "x".repeat(cap - 7)});
    let Err(failure) = bounded_document(over, "narrow the read") else {
        return Err("a document one byte over the cap was accepted".to_string());
    };
    assert_eq!(failure.code, CODE_RESULT_TOO_LARGE);
    assert_eq!(failure.recovery, "narrow the read");
    assert_eq!(
        failure.detail,
        format!(
            "document is {} bytes; the MCP response bound is {cap}",
            cap + 1
        )
    );
    Ok(())
}

#[test]
fn committed_withheld_remedy_routes_each_reason_to_its_own_recovery() {
    let head = committed_withheld_remedy(COMMITTED_HEAD_MOVED_REASON);
    assert!(head.starts_with("Run ripr_refresh again once the repository head settles"));
    let unestablished = format!("{COMMITTED_DIRTY_LIST_UNESTABLISHED} (git failed)");
    let list = committed_withheld_remedy(&unestablished);
    assert!(list.contains("check that git can read the repository"));
    let dirty = committed_withheld_remedy(
        "uncommitted Rust source or test files (src/h.rs) are read by the seam inventory and the committed findings never saw them",
    );
    assert!(dirty.starts_with("Commit the uncommitted Rust source or test files"));
    assert!(dirty.contains("source `worktree`"));
    // The head reason is matched exactly, not as a prefix.
    let extended = format!("{COMMITTED_HEAD_MOVED_REASON} again");
    assert!(committed_withheld_remedy(&extended).starts_with("Commit the uncommitted"));
    let distinct = [head, list, dirty];
    assert_eq!(
        distinct
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        3
    );
}

#[test]
fn card_withheld_details_embed_the_reason_and_their_own_recovery() {
    let committed = committed_card_withheld_detail("reason-alpha");
    assert!(committed.contains("analyzed committed content"));
    assert!(committed.contains("(reason-alpha)"));
    assert!(committed.contains("repair readiness and cards are withheld"));
    assert!(committed.ends_with(committed_withheld_remedy("reason-alpha")));
    let moved = committed_card_withheld_detail(COMMITTED_HEAD_MOVED_REASON);
    assert!(moved.ends_with("Run ripr_refresh again once the repository head settles"));
    let worktree = worktree_card_withheld_detail("reason-beta");
    assert!(worktree.contains("saved tracked-worktree edits"));
    assert!(worktree.contains("(reason-beta)"));
    assert!(worktree.contains("repair readiness and cards are withheld"));
    assert!(
        worktree.contains("run ripr_refresh with source `committed` for committed repair cards")
    );
    assert!(!worktree.contains("analyzed committed content"));
    assert!(!committed.contains("saved tracked-worktree edits"));
}

#[test]
fn refresh_retry_arguments_name_only_the_requested_source_and_base() -> Result<(), String> {
    let parse = |text: String| serde_json::from_str::<Value>(&text).map_err(|e| e.to_string());
    assert_eq!(
        parse(refresh_retry_arguments(None, RefreshSource::Committed))?,
        json!({"source": "committed"})
    );
    assert_eq!(
        parse(refresh_retry_arguments(Some("b"), RefreshSource::Committed))?,
        json!({"source": "committed", "base": "b"})
    );
    assert_eq!(
        parse(refresh_retry_arguments(None, RefreshSource::Worktree))?,
        json!({"source": "worktree"})
    );
    assert_eq!(
        parse(refresh_retry_arguments(Some("b"), RefreshSource::Worktree))?,
        json!({"source": "worktree", "base": "b"})
    );
    Ok(())
}

fn typed_failure(
    error: crate::core_error::CoreError,
    base: Option<&str>,
    source: RefreshSource,
) -> AttemptFailure {
    // An existing root: a vanished one takes the restart recovery instead.
    let failure = check_failure(&error, &std::env::temp_dir(), base, source);
    assert_eq!(failure.code, CODE_ANALYSIS_FAILED);
    assert!(
        failure
            .detail
            .starts_with("shared check authority failed: "),
        "{}",
        failure.detail
    );
    failure
}

#[test]
fn committed_check_failures_route_by_typed_identity_and_requested_base() {
    use crate::core_error::CoreError;
    let committed = RefreshSource::Committed;
    let unset = typed_failure(CoreError::base_unresolvable("no base"), None, committed);
    assert!(unset.recovery.contains("(the detail names candidates)"));
    // #13096: an omitted source no longer means committed, so the
    // committed retry names its source explicitly.
    assert!(
        unset
            .recovery
            .contains(r#"{"base":"<ref>","source":"committed"}"#)
    );
    assert!(!unset.recovery.contains("worktree"));
    let given = typed_failure(
        CoreError::base_unresolvable("bad base"),
        Some("gone"),
        committed,
    );
    assert!(given.recovery.contains("a different `base`"));
    // Omitting only `base` keeps the committed source.
    assert!(
        given
            .recovery
            .contains(r#"omit only `base` to use the default branch: {"source":"committed"}"#)
    );
    assert!(!given.recovery.contains("(the detail names candidates)"));
    for base in [None, Some("b")] {
        let unusable = typed_failure(
            CoreError::repository_root_unusable("no repo"),
            base,
            committed,
        );
        assert!(
            unusable
                .recovery
                .starts_with("restart the server with `ripr mcp --stdio --root <repository>`")
        );
        assert!(unusable.recovery.contains("then retry ripr_refresh"));
    }
    // Any other typed identity keeps the generic, source-bound retry.
    let other = typed_failure(
        CoreError::config_invalid("bad config"),
        Some("b"),
        committed,
    );
    assert!(other.recovery.starts_with("retry ripr_refresh with "));
    assert!(other.recovery.contains("run `"));
    assert!(!other.recovery.contains("(the detail names candidates)"));
    assert!(!other.recovery.contains("restart the server"));
}

#[test]
fn worktree_check_failures_carry_the_worktree_source_in_every_retry() -> Result<(), String> {
    use crate::core_error::CoreError;
    let worktree = RefreshSource::Worktree;
    let unset = typed_failure(CoreError::base_unresolvable("no base"), None, worktree);
    assert!(
        unset
            .recovery
            .contains(r#"{"base":"<ref>","source":"worktree"}"#)
    );
    let given = typed_failure(
        CoreError::base_unresolvable("bad base"),
        Some("gone"),
        worktree,
    );
    assert!(
        given
            .recovery
            .contains(r#"{"base":"<ref>","source":"worktree"}"#)
    );
    // Omitting only `base` keeps the worktree source.
    assert!(
        given
            .recovery
            .contains(r#"default branch: {"source":"worktree"}"#)
    );
    assert!(!given.recovery.contains("gone"));
    let unusable = typed_failure(
        CoreError::repository_root_unusable("no repo"),
        Some("kept"),
        worktree,
    );
    assert!(
        unusable
            .recovery
            .starts_with("restart the server with `ripr mcp --stdio --root <repository>`")
    );
    assert!(
        unusable
            .recovery
            .ends_with(r#"retry ripr_refresh with {"base":"kept","source":"worktree"}"#),
        "{}",
        unusable.recovery
    );
    let other = typed_failure(CoreError::config_invalid("bad config"), None, worktree);
    assert!(other.recovery.contains("--worktree --json"));
    Ok(())
}

#[test]
fn diagnostic_reason_vocabulary_is_the_exact_wire_spelling() {
    let overflow = [
        (
            DiagnosticOverflowReason::DocumentItemLimit,
            "document_item_limit",
        ),
        (
            DiagnosticOverflowReason::WorkspaceItemLimit,
            "workspace_item_limit",
        ),
        (
            DiagnosticOverflowReason::SerializedByteLimit,
            "serialized_byte_limit",
        ),
        (
            DiagnosticOverflowReason::InlineDetailLimit,
            "inline_detail_limit",
        ),
    ];
    for (reason, wire) in overflow {
        assert_eq!(overflow_reason_as_str(reason), wire);
    }
    let omitted = [
        (OmittedDiagnosticReason::ProfileFiltered, "profile_filtered"),
        (
            OmittedDiagnosticReason::DocumentItemLimit,
            "document_item_limit",
        ),
        (
            OmittedDiagnosticReason::WorkspaceItemLimit,
            "workspace_item_limit",
        ),
        (
            OmittedDiagnosticReason::SerializedByteLimit,
            "serialized_byte_limit",
        ),
    ];
    for (reason, wire) in omitted {
        assert_eq!(omitted_reason_as_str(reason), wire);
    }
}

#[test]
fn worktree_custody_fails_closed_on_missing_findings_or_unobserved_head() -> Result<(), String> {
    use crate::domain::LanguageId::Rust;
    // Agreeing digests and an observed matching head establish a commitment.
    let (out, findings, inventory) = refusal_inputs(Rust, Some("head-a"), b"a", b"a")?;
    let commitment = worktree_custody(&out, &findings, &inventory).map_err(|miss| miss.reason)?;
    assert!(!commitment.is_empty());
    // No findings: nothing was bound, so no commitment is claimed.
    let (mut none, findings, inventory) = refusal_inputs(Rust, Some("head-a"), b"a", b"a")?;
    none.findings.clear();
    let Err(miss) = worktree_custody(&none, &findings, &inventory) else {
        return Err("an empty refresh must not claim custody".to_string());
    };
    assert!(miss.reason.contains("no findings"), "{}", miss.reason);
    assert!(
        !miss.source_moved,
        "an empty refresh is not a move (#17764)"
    );
    // Unlike the committed path, an unobserved producer head is a refusal,
    // but a missing fact, not a move.
    let (out, findings, inventory) = refusal_inputs(Rust, None, b"a", b"a")?;
    let Err(miss) = worktree_custody(&out, &findings, &inventory) else {
        return Err("an unobserved head must not establish custody".to_string());
    };
    assert!(
        miss.reason.contains("or was not observed"),
        "{}",
        miss.reason
    );
    assert!(
        !miss.source_moved,
        "an unobserved head is not a move (#17764)"
    );
    // A moved head refuses even though the source digests agree.
    let (out, findings, inventory) = refusal_inputs(Rust, Some("head-b"), b"a", b"a")?;
    let Err(miss) = worktree_custody(&out, &findings, &inventory) else {
        return Err("a moved head must not establish custody".to_string());
    };
    assert!(
        miss.source_moved,
        "an observed head that differs moved (#17764)"
    );
    // Moved source bytes refuse and name the owner's path.
    let (out, findings, inventory) = refusal_inputs(Rust, Some("head-a"), b"a", b"b")?;
    let Err(miss) = worktree_custody(&out, &findings, &inventory) else {
        return Err("moved source must not establish custody".to_string());
    };
    assert!(miss.reason.contains("src/lib.rs"), "{}", miss.reason);
    assert!(miss.source_moved, "moved source bytes are a move (#17764)");
    Ok(())
}

/// #18063: the re-check comparison names added, removed, class-changed and
/// related-test-count-changed items, counts the rest as unchanged, lists the
/// unchanged items that still carry a static limitation, caps each list at
/// 20 beside an exact total, and reads another base as not comparable.
#[test]
fn since_previous_names_each_kind_of_movement_and_caps_lists() -> Result<(), String> {
    let item = |class: &str, related: Option<u64>, limit: Option<&str>| ItemDigest {
        class: class.to_string(),
        related_tests_total: related,
        static_limitation: limit.map(str::to_string),
        line: 1,
        finding_id: String::new(),
    };
    let digest = |id: &str, base: Option<&str>, items: Vec<(String, ItemDigest)>| SnapshotDigest {
        snapshot_id: id.to_string(),
        base: base.map(str::to_string),
        source: RefreshSource::Committed,
        items: items
            .into_iter()
            .map(|(id, item)| (id, vec![item]))
            .collect(),
    };
    let before = vec![
        ("gone".to_string(), item("weakly_exposed", Some(1), None)),
        ("moved".to_string(), item("weakly_exposed", Some(1), None)),
        (
            "more_tests".to_string(),
            item("weakly_exposed", Some(1), None),
        ),
        (
            "limited".to_string(),
            item("static_unknown", None, Some("lim")),
        ),
    ];
    let mut after = vec![
        ("moved".to_string(), item("exposed", Some(2), None)),
        (
            "more_tests".to_string(),
            item("weakly_exposed", Some(3), None),
        ),
        (
            "limited".to_string(),
            item("static_unknown", None, Some("lim")),
        ),
    ];
    for n in 0..25 {
        after.push((format!("new_{n:02}"), item("weakly_exposed", Some(0), None)));
    }
    let previous = digest("a", None, before);
    let now = digest("b", None, after);
    let delta = since_previous_digests(&previous, &now);
    assert_eq!(delta["comparable"], true, "{delta}");
    assert_eq!(delta["identical"], false, "{delta}");
    assert_eq!(delta["added_total"], 25, "{delta}");
    assert_eq!(delta["added"].as_array().map(Vec::len), Some(20), "{delta}");
    assert_eq!(delta["removed"], json!(["gone"]), "{delta}");
    assert_eq!(
        delta["class_changed"],
        json!([{ "canonical_id": "moved", "before": "weakly_exposed", "after": "exposed" }]),
        "{delta}"
    );
    assert_eq!(delta["related_tests_changed_total"], 2, "{delta}");
    assert_eq!(delta["unchanged"], 2, "{delta}");
    assert_eq!(
        delta["unchanged_with_static_limitation"],
        json!([{ "canonical_id": "limited", "static_limitation": "lim" }]),
        "{delta}"
    );
    let other_base = digest("c", Some("HEAD"), Vec::new());
    let cross = since_previous_digests(&previous, &other_base);
    assert_eq!(cross["comparable"], false, "{cross}");
    assert!(
        cross["note"]
            .as_str()
            .unwrap_or_default()
            .contains("different base"),
        "{cross}"
    );
    Ok(())
}

/// Only an absent or replaced root needs a restart; a permission or other I/O
/// failure can clear while the session runs (#20434).
#[test]
fn only_an_absent_or_replaced_root_counts_as_gone() {
    use std::io::{Error, ErrorKind};
    assert!(!super::stat_says_gone(Ok(true)));
    assert!(super::stat_says_gone(Ok(false)));
    for kind in [ErrorKind::NotFound, ErrorKind::NotADirectory] {
        assert!(super::stat_says_gone(Err(Error::from(kind))), "{kind:?}");
    }
    for kind in [ErrorKind::PermissionDenied, ErrorKind::Other] {
        assert!(!super::stat_says_gone(Err(Error::from(kind))), "{kind:?}");
    }
}

fn shared_member(finding: &str, line: u64, class: &str) -> ItemDigest {
    ItemDigest {
        class: class.to_string(),
        related_tests_total: Some(1),
        static_limitation: None,
        line,
        finding_id: finding.to_string(),
    }
}

fn shared_digest(snapshot: &str, members: Vec<ItemDigest>) -> SnapshotDigest {
    SnapshotDigest {
        snapshot_id: snapshot.to_string(),
        base: None,
        source: RefreshSource::Committed,
        items: [("shared".to_string(), members)].into_iter().collect(),
    }
}

/// #20431: members of one shared canonical id are counted one by one. Alike
/// members can be paired whatever their count; a moved line is not a change.
#[test]
fn since_previous_counts_each_member_of_a_shared_id() {
    let two = shared_digest(
        "a",
        vec![
            shared_member("f", 3, "weakly_exposed"),
            shared_member("f.2", 6, "weakly_exposed"),
        ],
    );

    let same = since_previous_digests(&two, &two);
    assert_eq!(same["unchanged"], 2, "{same}");
    assert_eq!(same["added_total"], 0, "{same}");
    assert_eq!(same["removed_total"], 0, "{same}");

    // The first goes away and the survivor takes its finding id.
    let one = shared_digest("b", vec![shared_member("f", 6, "weakly_exposed")]);
    let removed = since_previous_digests(&two, &one);
    assert_eq!(removed["removed"], json!(["shared"]), "{removed}");
    assert_eq!(removed["class_changed_total"], 0, "{removed}");
    assert_eq!(removed["unchanged"], 1, "{removed}");
    // The member on the surviving line is the kept one.
    let added = since_previous_digests(&one, &two);
    assert_eq!(added["added"], json!(["f"]), "{added}");
    assert_eq!(added["unchanged"], 1, "{added}");

    let moved = shared_digest(
        "c",
        vec![
            shared_member("f", 6, "weakly_exposed"),
            shared_member("f.2", 9, "weakly_exposed"),
        ],
    );
    let shifted = since_previous_digests(&two, &moved);
    assert_eq!(shifted["class_changed_total"], 0, "{shifted}");
    assert_eq!(shifted["unchanged"], 2, "{shifted}");
}

/// #20431: two members that swap classes are two class changes, never two
/// unchanged items.
#[test]
fn since_previous_reports_a_class_swap_between_shared_members() {
    let before = shared_digest(
        "a",
        vec![
            shared_member("f", 3, "weakly_exposed"),
            shared_member("f.2", 6, "exposed"),
        ],
    );
    let swapped = shared_digest(
        "b",
        vec![
            shared_member("f", 3, "exposed"),
            shared_member("f.2", 6, "weakly_exposed"),
        ],
    );
    let since = since_previous_digests(&before, &swapped);
    assert_eq!(
        since["class_changed"],
        json!([
            { "canonical_id": "shared", "finding_id": "f", "before": "weakly_exposed", "after": "exposed" },
            { "canonical_id": "shared", "finding_id": "f.2", "before": "exposed", "after": "weakly_exposed" },
        ]),
        "{since}"
    );
    assert_eq!(since["unchanged"], 0, "{since}");
}

/// #20431: when the count changes and the members differ, which one remains
/// is not known, so a regressed survivor is never counted as unchanged, on
/// either line.
#[test]
fn since_previous_never_hides_a_regression_when_a_shared_group_shrinks() {
    let two = shared_digest(
        "a",
        vec![
            shared_member("f", 3, "weakly_exposed"),
            shared_member("f.2", 6, "exposed"),
        ],
    );
    for line in [3, 6] {
        let one = shared_digest("b", vec![shared_member("f", line, "weakly_exposed")]);
        let since = since_previous_digests(&two, &one);
        assert_eq!(since["unchanged"], 0, "{since}");
        assert_eq!(since["removed"], json!(["shared", "shared"]), "{since}");
        assert_eq!(since["added"], json!(["shared"]), "{since}");
        let grown = since_previous_digests(&one, &two);
        assert_eq!(grown["unchanged"], 0, "{grown}");
        assert_eq!(grown["removed"], json!(["shared"]), "{grown}");
        assert_eq!(grown["added"], json!(["f", "f.2"]), "{grown}");
    }
}

#[test]
fn seam_inventory_gather_failure_source_moved_only_for_mid_analysis_drift() -> Result<(), String> {
    assert!(
        super::super::repair_card::inventory_gather_failure_source_moved(&AttemptFailure::new(
            CODE_ANALYSIS_FAILED,
            "the seam inventory authority failed during refresh: workspace Rust sources under /tmp changed during analysis; retry the run",
            "retry",
        ))
    );
    assert!(
        !super::super::repair_card::inventory_gather_failure_source_moved(&AttemptFailure::new(
            CODE_ANALYSIS_FAILED,
            "the analyzed repository head could not be resolved: missing ref",
            "retry",
        ))
    );
    Ok(())
}

#[test]
fn inventory_authority_failure_keeps_source_moved_when_detail_is_truncated() -> Result<(), String> {
    let root = std::iter::repeat_n("abcdefgh/".to_string(), 60).collect::<String>();
    let error = format!(
        "workspace Rust sources under {root}{} changed during analysis; retry the run",
        "x".repeat(100)
    );
    let failure = super::super::repair_card::inventory_authority_attempt_failure(&error);
    if failure
        .detail
        .contains(super::super::repair_card::SEAM_INVENTORY_CHANGED_DURING_ANALYSIS)
    {
        return Err("test root must be long enough to truncate the marker from detail".to_string());
    }
    if !super::super::repair_card::inventory_gather_failure_source_moved(&failure) {
        return Err(format!(
            "source movement must survive detail truncation: {}",
            failure.detail
        ));
    }
    Ok(())
}

/// #21862: an inventory failure because source moved during the inventory read
/// is the same mid-refresh move family as #17764 for freshness and gap reads.
#[test]
fn worktree_snapshot_with_inventory_mid_change_is_not_fresh_and_refuses_gap() -> Result<(), String>
{
    use std::sync::Arc;

    let mut equal = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
    equal.findings.push(gaps::test_finding()?);
    let reason = "the seam inventory could not be gathered (analysis_failed): the seam inventory authority failed during refresh: workspace Rust sources under /repo changed during analysis; retry the run";
    let admission = super::super::repair_admission::SeamAdmission::withheld(
        &equal.findings,
        super::super::repair_admission::SEAM_WORKTREE_SOURCE,
        &worktree_card_withheld_detail(reason),
    );
    let snapshot = Snapshot::from_output_with_custody(
        &equal,
        Some("root:sha256:test"),
        &admission,
        RefreshSource::Worktree,
        SourceCustody::NotEstablished {
            reason: reason.to_string(),
            source_moved: true,
        },
    )
    .map_err(|failure| failure.detail)?;
    let canonical_id = snapshot
        .items
        .first()
        .map(|item| item.canonical_id.clone())
        .ok_or("expected one item")?;
    let session = WorkspaceSession {
        last_good: Some(Arc::new(snapshot)),
        desired_source: RefreshSource::Worktree,
        desired_source_defaulted: false,
        ..Default::default()
    };
    let refresh = refresh_document(&session);
    if refresh["fresh_for_working_tree"] != json!(false) {
        return Err(format!(
            "an inventory mid-change snapshot is not fresh: {refresh}"
        ));
    }
    let scope = refresh["scope"]
        .as_object()
        .ok_or_else(|| format!("scope must disclose withheld custody: {refresh}"))?;
    if scope.get("consumed_source_commitment") != Some(&json!("not_established")) {
        return Err(format!("commitment must be withheld: {refresh}"));
    }
    let refusal = session
        .require_item_sources_unchanged(Some(Path::new(".")), &canonical_id, None, "gap evidence")
        .err()
        .ok_or("gap evidence must refuse a mid-move snapshot")?;
    if refusal.code != CODE_STALE_SNAPSHOT {
        return Err(format!(
            "expected stale_snapshot, got {}: {}",
            refusal.code, refusal.detail
        ));
    }
    Ok(())
}

/// Control for #21862: established producer custody stays fresh at refresh.
#[test]
fn established_worktree_snapshot_refresh_is_fresh() -> Result<(), String> {
    use std::sync::Arc;

    let mut equal = output(AnalysisOutcomeKind::CompleteWithFindings, 1, Vec::new())?;
    equal.findings.push(gaps::test_finding()?);
    let admission = super::super::repair_admission::SeamAdmission::withheld(
        &equal.findings,
        super::super::repair_admission::SEAM_WORKTREE_SOURCE,
        "control: established custody",
    );
    let snapshot = Snapshot::from_output_with_custody(
        &equal,
        Some("root:sha256:test"),
        &admission,
        RefreshSource::Worktree,
        SourceCustody::Established {
            commitment: "sha256:established".to_string(),
        },
    )
    .map_err(|failure| failure.detail)?;
    let session = WorkspaceSession {
        last_good: Some(Arc::new(snapshot)),
        desired_source: RefreshSource::Worktree,
        desired_source_defaulted: false,
        ..Default::default()
    };
    if refresh_document(&session)["fresh_for_working_tree"] != json!(true) {
        return Err("established worktree custody must stay fresh".to_string());
    }
    Ok(())
}
