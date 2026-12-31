#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use crate::analysis_outcome::{
    AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
    AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};
use crate::app::Mode;
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, ExposureClass, Finding, LanguageStatus, OracleKind,
    OracleStrength, Probe, ProbeFamily, ProbeId, RelatedTest, RelationConfidence, RevealEvidence,
    RiprEvidence, SourceLocation, StageEvidence, StageState, SymbolId,
};
use crate::lsp::gap_artifacts::{GapArtifactRejection, ValidatedGapArtifact};
use crate::lsp::state::{AnalysisSnapshot, RefreshMetadata};
use crate::lsp::{OPEN_RELATED_TEST_COMMAND, SHOW_RELATED_TEST_COMMAND};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;
use tower_lsp_server::ls_types::{Diagnostic, Position, Range};

fn parse_uri(s: &str) -> Result<Uri, String> {
    s.parse()
        .map_err(|e| format!("failed to parse test URI {s}: {e}"))
}

fn make_related_test(i: usize) -> RelatedTest {
    RelatedTest {
        name: format!("test_{i}"),
        file: PathBuf::from("tests/lib.rs"),
        line: 10 + i,
        oracle: None,
        oracle_kind: OracleKind::Unknown,
        oracle_strength: OracleStrength::Weak,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

fn make_finding(
    file: &str,
    line: usize,
    class: ExposureClass,
    related_test_count: usize,
    language_status: Option<LanguageStatus>,
) -> Finding {
    let related_tests = (0..related_test_count).map(make_related_test).collect();
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: format!("probe:{file}:{line}:test_family:aabbccdd"),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId(format!("probe:{file}:{line}:test_family:aabbccdd")),
            location: SourceLocation::new(file, line, 1),
            owner: Some(SymbolId("owner::fn".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Value,
            before: None,
            after: Some("true".to_string()),
            expression: "x > 0".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class,
        ripr: RiprEvidence {
            reach: StageEvidence::new(StageState::Yes, Confidence::High, "reachable"),
            infect: StageEvidence::new(StageState::Yes, Confidence::High, "infectable"),
            propagate: StageEvidence::new(StageState::Yes, Confidence::Medium, "propagatable"),
            reveal: RevealEvidence {
                observe: StageEvidence::new(StageState::Weak, Confidence::Medium, "observed"),
                discriminate: StageEvidence::new(
                    StageState::Weak,
                    Confidence::Medium,
                    "discriminated",
                ),
            },
        },
        confidence: 1.0,
        evidence: Vec::new(),
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests,
        recommended_next_step: None,
        language: None,
        language_status,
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

fn language_adapter_producer_failure_limitation(path: &str) -> Result<AnalysisLimitation, String> {
    let recovery = AnalysisRecovery::new(
        AnalysisRecoveryKind::InspectFailure,
        crate::analysis_outcome::RUST_PARSE_FAILURE_RECOVERY,
    )?;
    AnalysisLimitation::new(
        AnalysisLimitationKind::ProducerFailure,
        AnalysisStage::LanguageAdapter,
        recovery,
    )
    .with_path(path)
}

fn snapshot_with_parse_failure_limitation(
    root: &str,
    findings: Vec<Finding>,
    limitation: AnalysisLimitation,
) -> Result<AnalysisSnapshot, String> {
    let mut snapshot = make_snapshot_with_findings(root, findings);
    snapshot.analysis_outcome = Some(AnalysisOutcome::new(
        AnalysisOutcomeKind::PartialWithLimitations,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            finding_count: snapshot.findings.len() as u64,
            ..AnalysisOutcomeCounts::default()
        },
        vec![limitation],
    )?);
    Ok(snapshot)
}

fn make_snapshot_with_findings(root: &str, findings: Vec<Finding>) -> AnalysisSnapshot {
    // Build a diagnostics_by_uri that satisfies is_consistent():
    // one diagnostic per finding, each carrying "finding_id".
    let mut diagnostics_by_uri = BTreeMap::new();
    for finding in &findings {
        let file = &finding.probe.location.file;
        let absolute = if file.is_absolute() {
            file.clone()
        } else {
            PathBuf::from(root).join(file)
        };
        if let Ok(uri) = file_uri_for_path(&absolute) {
            let line = finding.probe.location.line.saturating_sub(1) as u32;
            let diag = Diagnostic {
                range: Range {
                    start: Position { line, character: 0 },
                    end: Position {
                        line,
                        character: 120,
                    },
                },
                severity: None,
                code: None,
                code_description: None,
                source: Some("ripr".to_string()),
                message: "test".to_string(),
                related_information: None,
                tags: None,
                data: Some(serde_json::json!({ "finding_id": finding.id })),
            };
            diagnostics_by_uri
                .entry(uri)
                .or_insert_with(Vec::new)
                .push(diag);
        }
    }
    AnalysisSnapshot {
        root: PathBuf::from(root),
        rust_consumed_sources: Default::default(),
        input_identity: None,
        base: None,
        mode: Mode::Draft,
        refresh: RefreshMetadata::default(),
        findings,
        analysis_outcome: None,
        diagnostic_profile: crate::config::LspDiagnosticProfile::Full,
        classified_seams: Vec::new(),
        repair_card_candidate_seams: None,
        gap_artifacts: Vec::<ValidatedGapArtifact>::new(),
        gap_artifact_rejections: Vec::<GapArtifactRejection>::new(),
        harness_facts: super::super::state::HarnessFactsOnSnapshot::NotRegistered,
        diagnostics_by_uri: diagnostics_by_uri.into(),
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
    }
}

#[test]
fn lens_view_identity_ignores_wall_clock_age() -> Result<(), String> {
    // The wall-clock trap (#2032): a byte-identical re-commit differs only
    // in refresh metadata, which the hover renders as the snapshot age
    // title suffix. The structured identity must NOT change, or every
    // snapshot would falsely trigger a codeLens refresh.
    let root = "/workspace";
    let finding = make_finding("src/lib.rs", 10, ExposureClass::Exposed, 2, None);
    let first = make_snapshot_with_findings(root, vec![finding.clone()]);
    let mut second = make_snapshot_with_findings(root, vec![finding]);
    second.refresh.generated_at = first
        .refresh
        .generated_at
        .checked_add(Duration::from_hours(1))
        .ok_or_else(|| "failed to offset test timestamp".to_string())?;
    second.refresh.duration = Some(Duration::from_millis(42));

    if lens_view_identity(&first) != lens_view_identity(&second) {
        return Err(
            "wall-clock-only snapshot difference must not change the lens-view identity"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn lens_view_identity_tracks_semantic_lens_fields() -> Result<(), String> {
    let root = "/workspace";
    let base = lens_view_identity(&make_snapshot_with_findings(
        root,
        vec![make_finding(
            "src/lib.rs",
            10,
            ExposureClass::Exposed,
            2,
            None,
        )],
    ));

    let count_changed = lens_view_identity(&make_snapshot_with_findings(
        root,
        vec![make_finding(
            "src/lib.rs",
            10,
            ExposureClass::Exposed,
            3,
            None,
        )],
    ));
    if base == count_changed {
        return Err("a related-test count change must change the lens-view identity".to_string());
    }

    let class_changed = lens_view_identity(&make_snapshot_with_findings(
        root,
        vec![make_finding(
            "src/lib.rs",
            10,
            ExposureClass::WeaklyExposed,
            2,
            None,
        )],
    ));
    if base == class_changed {
        return Err("a classification change must change the lens-view identity".to_string());
    }

    let line_changed = lens_view_identity(&make_snapshot_with_findings(
        root,
        vec![make_finding(
            "src/lib.rs",
            11,
            ExposureClass::Exposed,
            2,
            None,
        )],
    ));
    if base == line_changed {
        return Err("a lens line change must change the lens-view identity".to_string());
    }

    let preview_changed = lens_view_identity(&make_snapshot_with_findings(
        root,
        vec![make_finding(
            "src/lib.rs",
            10,
            ExposureClass::Exposed,
            2,
            Some(LanguageStatus::Preview),
        )],
    ));
    if base == preview_changed {
        return Err("a preview-marker change must change the lens-view identity".to_string());
    }

    // Findings order alone does not change the visible lens set.
    let finding_a = make_finding("src/a.rs", 10, ExposureClass::Exposed, 1, None);
    let finding_b = make_finding("src/b.rs", 20, ExposureClass::NoStaticPath, 0, None);
    let ordered = lens_view_identity(&make_snapshot_with_findings(
        root,
        vec![finding_a.clone(), finding_b.clone()],
    ));
    let reversed = lens_view_identity(&make_snapshot_with_findings(
        root,
        vec![finding_b, finding_a],
    ));
    if ordered != reversed {
        return Err("findings order must not change the lens-view identity".to_string());
    }

    // The snapshot's input identity is part of the view identity.
    let mut identified = make_snapshot_with_findings(
        root,
        vec![make_finding(
            "src/lib.rs",
            10,
            ExposureClass::Exposed,
            2,
            None,
        )],
    );
    let config = crate::lsp::config::LspAnalysisConfig::default();
    identified.input_identity = Some(
        crate::lsp::input_identity::LspAnalysisInputIdentity::from_refresh_inputs(
            PathBuf::from(root),
            7,
            &config,
        ),
    );
    if lens_view_identity(&identified) == base {
        return Err("an input-identity change must change the lens-view identity".to_string());
    }
    Ok(())
}

#[test]
fn code_lens_wire_advertises_an_honest_registered_refresh() -> Result<(), String> {
    let provider = super::super::capabilities::initialize_result()
        .capabilities
        .execute_command_provider
        .ok_or("missing actual command advertisement")?;
    for status in [None, Some(LanguageStatus::Preview)] {
        let preview = status.is_some();
        let finding = make_finding("src/lib.rs", 10, ExposureClass::Exposed, 2, status);
        let snapshot = make_snapshot_with_findings("/workspace", vec![finding]);
        let uri = parse_uri("file:///workspace/src/lib.rs")?;
        let lenses =
            code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported());
        if lenses.len() != 1 {
            return Err(format!(
                "wire control must emit exactly one lens: {lenses:?}"
            ));
        }
        let lens = lenses.first().ok_or("missing actual emitted lens")?;
        let wire = serde_json::to_value(lens).map_err(|error| error.to_string())?;
        let command = wire.get("command").ok_or("missing wire command")?;
        let id = command
            .get("command")
            .and_then(serde_json::Value::as_str)
            .ok_or("missing wire command identifier")?;
        if id != "ripr.refresh" {
            return Err(format!("lens must offer registered refresh, got {id:?}"));
        }
        if !provider.commands.iter().any(|advertised| advertised == id) {
            return Err(format!("emitted command was not advertised: {id}"));
        }
        let title = command
            .get("title")
            .and_then(serde_json::Value::as_str)
            .ok_or("missing wire command title")?;
        if !title.contains("2 related tests")
            || !title.ends_with("· refresh saved workspace")
            || !title.contains("exposed")
            || !title.contains("· static ·")
            || preview != title.contains("preview")
        {
            return Err(format!(
                "refresh action lost its honest static summary: {title}"
            ));
        }
        if command
            .get("arguments")
            .is_some_and(|arguments| !arguments.is_null())
        {
            return Err("lens refresh must not introduce command arguments".into());
        }
    }
    Ok(())
}

#[test]
fn code_lens_response_collapses_identical_lenses_on_one_line() -> Result<(), String> {
    let first = make_finding("src/lib.rs", 10, ExposureClass::Exposed, 3, None);
    // A distinct probe on the same expression line that renders the same
    // title: the case the user sees, so dedupe cannot key on finding id.
    let mut twin = make_finding("src/lib.rs", 10, ExposureClass::Exposed, 3, None);
    twin.id = "probe:src/lib.rs:10:return_value:11223344".to_string();
    twin.probe.id = ProbeId(twin.id.clone());
    twin.probe.family = ProbeFamily::ReturnValue;
    // Another function's row keeps its own lens even with the same title.
    let mut other_line = make_finding("src/lib.rs", 20, ExposureClass::Exposed, 3, None);
    other_line.probe.owner = Some(SymbolId("owner::other_fn".to_string()));
    let different = make_finding("src/lib.rs", 10, ExposureClass::Exposed, 5, None);
    let snapshot =
        make_snapshot_with_findings("/workspace", vec![first, twin, other_line, different]);
    let uri = parse_uri("file:///workspace/src/lib.rs")?;

    let lenses = code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported());

    // Twin on the same line with the same title collapses; a distinct line
    // and a distinct title on the same line both survive.
    let survivors: Vec<(u32, String)> = lenses
        .iter()
        .map(|lens| {
            let title = lens
                .command
                .as_ref()
                .map(|command| command.title.clone())
                .unwrap_or_default();
            (lens.range.start.line, title)
        })
        .collect();
    let lines: Vec<u32> = survivors.iter().map(|(line, _)| *line).collect();
    if lines != vec![9, 9, 19] {
        return Err(format!(
            "expected survivors on lines [9, 9, 19] in row order, got {survivors:?}"
        ));
    }
    if survivors[0].1 == survivors[1].1 || !survivors[1].1.contains('5') {
        return Err(format!(
            "the distinct title on line 9 must survive: {survivors:?}"
        ));
    }
    if survivors[0].1 != survivors[2].1 {
        return Err(format!(
            "same-count lenses must share a title: {survivors:?}"
        ));
    }
    Ok(())
}

#[test]
fn code_lens_response_collapses_identical_lenses_within_one_function() -> Result<(), String> {
    // Two changed lines of one function that read the same: the editor
    // shows one lens on the topmost row, not a copy above each line.
    let lower = make_finding("src/lib.rs", 3, ExposureClass::Exposed, 2, None);
    let upper = make_finding("src/lib.rs", 2, ExposureClass::Exposed, 2, None);
    // Same function, different evidence: its own lens survives.
    let distinct = make_finding("src/lib.rs", 4, ExposureClass::Exposed, 4, None);
    // Same title in a probe with no owner: no function to collapse into.
    let mut ownerless = make_finding("src/lib.rs", 8, ExposureClass::Exposed, 2, None);
    ownerless.probe.owner = None;
    let mut ownerless_twin = make_finding("src/lib.rs", 9, ExposureClass::Exposed, 2, None);
    ownerless_twin.probe.owner = None;
    let snapshot = make_snapshot_with_findings(
        "/workspace",
        vec![lower, upper, distinct, ownerless, ownerless_twin],
    );
    let uri = parse_uri("file:///workspace/src/lib.rs")?;

    let lenses = code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported());

    let lines: Vec<u32> = lenses.iter().map(|lens| lens.range.start.line).collect();
    if lines != vec![1, 3, 7, 8] {
        return Err(format!(
            "expected one lens for the function on its top row plus the distinct and ownerless rows, got {lines:?}"
        ));
    }

    // A nested function whose identical lens lands on the row the outer
    // function's lens moves to: one lens on that row, not two stacked.
    let outer_low = make_finding("src/lib.rs", 13, ExposureClass::Exposed, 2, None);
    let mut nested = make_finding("src/lib.rs", 12, ExposureClass::Exposed, 2, None);
    nested.probe.owner = Some(SymbolId("owner::nested".to_string()));
    let outer_high = make_finding("src/lib.rs", 12, ExposureClass::Exposed, 2, None);
    let stacked = make_snapshot_with_findings("/workspace", vec![outer_low, nested, outer_high]);
    let stacked_lines: Vec<u32> =
        code_lens_response(&uri, Some(&stacked), &ClientFeatureProfile::unsupported())
            .iter()
            .map(|lens| lens.range.start.line)
            .collect();
    if stacked_lines != vec![11] {
        return Err(format!(
            "identical lenses moved onto one row must collapse, got {stacked_lines:?}"
        ));
    }
    Ok(())
}

#[test]
fn code_lens_response_truncates_with_disclosure_beyond_file_cap() -> Result<(), String> {
    // More qualifying findings than the per-file lens bound: the response
    // must carry the bound plus one visible disclosure lens, never a silent
    // truncation. Distinct owners keep each lens on its own row (same-owner
    // lenses collapse onto the topmost row by design).
    let mut findings = Vec::new();
    for line in 1..=55usize {
        let mut finding = make_finding("src/lib.rs", line, ExposureClass::Exposed, 1, None);
        finding.probe.owner = Some(SymbolId(format!("owner::fn_{line}")));
        finding.id = format!("probe:src/lib.rs:{line}:test_family:aabbccdd");
        finding.probe.id = ProbeId(finding.id.clone());
        findings.push(finding);
    }
    let snapshot = make_snapshot_with_findings("/workspace", findings);
    let uri = parse_uri("file:///workspace/src/lib.rs")?;

    let lenses = code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported());

    if lenses.len() != MAX_CODE_LENSES_PER_FILE + 1 {
        return Err(format!(
            "expected {} finding lenses plus one disclosure lens, got {}",
            MAX_CODE_LENSES_PER_FILE,
            lenses.len()
        ));
    }
    let disclosure = lenses.last().ok_or("missing disclosure lens")?;
    let title = disclosure
        .command
        .as_ref()
        .map(|command| command.title.clone())
        .unwrap_or_default();
    if !title.contains("+5 more") || !title.contains("ripr/listActionableItems") {
        return Err(format!(
            "disclosure lens must name the omitted count and retrieval route, got {title:?}"
        ));
    }
    let omitted = disclosure
        .data
        .as_ref()
        .and_then(|data| data.get("omitted_count"))
        .and_then(serde_json::Value::as_u64);
    if omitted != Some(5) {
        return Err(format!(
            "disclosure lens must carry omitted_count 5, got {:?}",
            disclosure.data
        ));
    }
    Ok(())
}

#[test]
fn code_lens_response_reports_real_related_test_count() -> Result<(), String> {
    let root = "/workspace";
    let finding = make_finding("src/lib.rs", 10, ExposureClass::Exposed, 3, None);
    let snapshot = make_snapshot_with_findings(root, vec![finding]);
    let uri = parse_uri("file:///workspace/src/lib.rs")?;

    let lenses = code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported());

    if lenses.len() != 1 {
        return Err(format!("expected exactly 1 lens, got {}", lenses.len()));
    }
    let title = lenses[0]
        .command
        .as_ref()
        .ok_or("expected command (title) in lens")?
        .title
        .clone();
    if !title.contains("3") {
        return Err(format!("title should cite 3 related tests, got: {title}"));
    }
    if !title.contains("exposed") {
        return Err(format!("title should cite class 'exposed', got: {title}"));
    }
    // Line should be 0-indexed (10 - 1 = 9)
    let line = lenses[0].range.start.line;
    if line != 9 {
        return Err(format!("expected lens at line 9 (0-indexed), got {line}"));
    }
    Ok(())
}

#[test]
fn code_lens_response_zero_related_tests_is_honest() -> Result<(), String> {
    let root = "/workspace";
    let finding = make_finding("src/lib.rs", 5, ExposureClass::NoStaticPath, 0, None);
    let snapshot = make_snapshot_with_findings(root, vec![finding]);
    let uri = parse_uri("file:///workspace/src/lib.rs")?;

    let lenses = code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported());

    if lenses.len() != 1 {
        return Err(format!("expected 1 lens, got {}", lenses.len()));
    }
    let title = lenses[0]
        .command
        .as_ref()
        .ok_or("expected command in lens")?
        .title
        .clone();
    if !title.contains("no static test path found") {
        return Err(format!(
            "title must say no static test path found, got: {title}"
        ));
    }
    if !title.contains("no path") {
        return Err(format!(
            "title must include plain class label 'no path', got: {title}"
        ));
    }
    // Test guard: confirm the lens title uses none of the forbidden
    // static-language vocabulary (delegates to the shared helper, which
    // holds the flagged terms on stable, fmt-safe array lines).
    if !lens_title_is_static_language_clean(&title) {
        return Err(format!(
            "title must not use forbidden static-language vocabulary, got: {title}"
        ));
    }
    Ok(())
}

#[test]
fn related_test_lens_title_no_static_path_never_claims_related_test_grip() -> Result<(), String> {
    for count in [0_usize, 1, 3] {
        let finding = make_finding("src/lib.rs", 5, ExposureClass::NoStaticPath, count, None);
        let title = related_test_lens_title(&finding);
        if !title.contains("no static test path found") {
            return Err(format!(
                "NoStaticPath count={count} must not imply reach, got: {title}"
            ));
        }
        if title.contains("related test") {
            return Err(format!(
                "NoStaticPath count={count} must not cite related-test count, got: {title}"
            ));
        }
        if !title.contains("no path") {
            return Err(format!(
                "NoStaticPath must include plain class label, got: {title}"
            ));
        }
    }
    Ok(())
}

/// A `NoStaticPath` lens names what static analysis did not find, not a
/// claim that no test reaches the change: a transitive helper path is a
/// static-analysis limitation that does not establish a missing test.
#[test]
fn related_test_lens_title_no_static_path_names_the_static_limit() {
    for count in [0_usize, 2] {
        let stable = make_finding("src/lib.rs", 5, ExposureClass::NoStaticPath, count, None);
        assert_eq!(
            related_test_lens_title(&stable),
            "ripr: no static test path found (no path) · static"
        );
        let preview = make_finding(
            "src/lib.rs",
            5,
            ExposureClass::NoStaticPath,
            count,
            Some(LanguageStatus::Preview),
        );
        assert_eq!(
            related_test_lens_title(&preview),
            "preview: no static test path found (no path) · static"
        );
    }
}

#[test]
fn related_test_lens_title_pluralizes_related_test_count() -> Result<(), String> {
    let one = related_test_lens_title(&make_finding(
        "src/lib.rs",
        1,
        ExposureClass::Exposed,
        1,
        None,
    ));
    if !one.contains("1 related test (exposed)") || one.contains("1 related tests") {
        return Err(format!("expected singular related test label, got: {one}"));
    }
    let many = related_test_lens_title(&make_finding(
        "src/lib.rs",
        1,
        ExposureClass::Exposed,
        2,
        None,
    ));
    if !many.contains("2 related tests (exposed)") {
        return Err(format!("expected plural related tests label, got: {many}"));
    }
    Ok(())
}

#[test]
fn code_lens_response_preview_finding_softens() -> Result<(), String> {
    let root = "/workspace";
    let finding = make_finding(
        "src/service.ts",
        20,
        ExposureClass::Exposed,
        1,
        Some(LanguageStatus::Preview),
    );
    let snapshot = make_snapshot_with_findings(root, vec![finding]);
    let uri = parse_uri("file:///workspace/src/service.ts")?;

    let lenses = code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported());

    if lenses.len() != 1 {
        return Err(format!("expected 1 lens, got {}", lenses.len()));
    }
    let title = lenses[0]
        .command
        .as_ref()
        .ok_or("expected command in lens")?
        .title
        .clone();
    if !title.starts_with("preview: 1 related test (exposed) · static") {
        return Err(format!(
            "preview finding must lead with the preview tier and class, got: {title}"
        ));
    }
    // #14462: the tier is named once, not again inside the parentheses.
    if title.matches("preview").count() != 1 {
        return Err(format!(
            "preview must appear once in the title, got: {title}"
        ));
    }
    Ok(())
}

#[test]
fn code_lens_response_uncertain_class_does_not_claim_grip() -> Result<(), String> {
    let root = "/workspace";
    let finding = make_finding("src/lib.rs", 8, ExposureClass::ReachableUnrevealed, 2, None);
    let snapshot = make_snapshot_with_findings(root, vec![finding]);
    let uri = parse_uri("file:///workspace/src/lib.rs")?;

    let lenses = code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported());

    if lenses.len() != 1 {
        return Err(format!("expected 1 lens, got {}", lenses.len()));
    }
    let title = lenses[0]
        .command
        .as_ref()
        .ok_or("expected command in lens")?
        .title
        .clone();
    if !title.contains("no static check of this change") {
        return Err(format!(
            "uncertain class must state 'no static check of this change', got: {title}"
        ));
    }
    if !title.contains("unrevealed") {
        return Err(format!(
            "title must include plain class label 'unrevealed', got: {title}"
        ));
    }
    Ok(())
}

#[test]
fn code_lens_response_no_snapshot_emits_nothing() -> Result<(), String> {
    let uri = parse_uri("file:///workspace/src/lib.rs")?;
    let lenses = code_lens_response(&uri, None, &ClientFeatureProfile::unsupported());
    if !lenses.is_empty() {
        return Err(
            "no snapshot must produce empty Vec, not a fabricated 0-count lens".to_string(),
        );
    }
    Ok(())
}

#[test]
fn code_lens_response_filters_to_requested_file() -> Result<(), String> {
    let root = "/workspace";
    let finding_a = make_finding("src/a.rs", 10, ExposureClass::Exposed, 2, None);
    let finding_b = make_finding("src/b.rs", 20, ExposureClass::NoStaticPath, 0, None);
    let snapshot = make_snapshot_with_findings(root, vec![finding_a, finding_b]);

    let uri_a = parse_uri("file:///workspace/src/a.rs")?;
    let lenses = code_lens_response(
        &uri_a,
        Some(&snapshot),
        &ClientFeatureProfile::unsupported(),
    );

    if lenses.len() != 1 {
        return Err(format!(
            "expected 1 lens for file a (only its finding), got {}",
            lenses.len()
        ));
    }
    let title = lenses[0]
        .command
        .as_ref()
        .ok_or("expected command in lens")?
        .title
        .clone();
    if !title.contains("2") {
        return Err(format!(
            "lens for a.rs must cite 2 related tests, got: {title}"
        ));
    }
    Ok(())
}

fn navigating_client(
    commands: &[&str],
    show_document: bool,
) -> Result<ClientFeatureProfile, String> {
    let params: tower_lsp_server::ls_types::InitializeParams =
        serde_json::from_value(serde_json::json!({
            "capabilities": {
                "window": { "showDocument": { "support": show_document } },
                "experimental": {
                    "riprEditor": {
                        "version": "0.10.0",
                        "commands": commands,
                        "guardedTestEdit": false
                    }
                }
            }
        }))
        .map_err(|err| format!("fixture params must parse: {err}"))?;
    Ok(ClientFeatureProfile::from_initialize_params(&params))
}

/// A real workspace directory holding the files a navigating lens may
/// open (`tests/lib.rs`, `tests/other.rs`) so the existing-file check runs.
fn navigation_root(name: &str) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-lens-nav-{name}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(root.join("tests"))
        .map_err(|err| format!("create fixture dirs failed: {err}"))?;
    for file in ["tests/lib.rs", "tests/other.rs"] {
        std::fs::write(root.join(file), "fn t() {}\n")
            .map_err(|err| format!("write fixture failed: {err}"))?;
    }
    Ok(root)
}

fn root_str(root: &Path) -> Result<&str, String> {
    root.to_str()
        .ok_or_else(|| "non-utf8 temp root".to_string())
}

fn lenses_for(
    snapshot: &AnalysisSnapshot,
    file: &str,
    client: &ClientFeatureProfile,
) -> Result<Vec<CodeLens>, String> {
    let uri = file_uri_for_path(&snapshot.root.join(file))
        .map_err(|err| format!("fixture uri failed: {err}"))?;
    Ok(code_lens_response(&uri, Some(snapshot), client))
}

fn only_lens(
    snapshot: &AnalysisSnapshot,
    file: &str,
    client: &ClientFeatureProfile,
) -> Result<Command, String> {
    let mut lenses = lenses_for(snapshot, file, client)?;
    if lenses.len() != 1 {
        return Err(format!("expected exactly one lens, got {lenses:?}"));
    }
    lenses
        .remove(0)
        .command
        .ok_or_else(|| "lens carries no command".to_string())
}

fn target_of(command: &Command) -> Result<&serde_json::Value, String> {
    command
        .arguments
        .as_ref()
        .and_then(|args| args.first())
        .ok_or_else(|| format!("navigation lens must carry its target: {command:?}"))
}

fn exposed_finding(tests: usize) -> Finding {
    make_finding("src/lib.rs", 10, ExposureClass::Exposed, tests, None)
}

#[test]
fn lens_click_opens_the_related_test_when_the_row_has_a_target() -> Result<(), String> {
    let root = navigation_root("open")?;
    let snapshot = make_snapshot_with_findings(root_str(&root)?, vec![exposed_finding(2)]);
    let client = navigating_client(&[OPEN_RELATED_TEST_COMMAND], false)?;
    let command = only_lens(&snapshot, "src/lib.rs", &client)?;
    if command.command != OPEN_RELATED_TEST_COMMAND {
        return Err(format!("expected navigation, got {}", command.command));
    }
    let target = target_of(&command)?;
    let expected_uri = file_uri_for_path(&root.join("tests/lib.rs"))
        .map_err(|err| format!("uri failed: {err}"))?;
    if target.get("uri").and_then(|v| v.as_str()) != Some(expected_uri.as_str())
        || target.get("line").and_then(|v| v.as_u64()) != Some(10)
        || target.get("test_name").and_then(|v| v.as_str()) != Some("test_0")
    {
        return Err(format!("unexpected navigation target: {target}"));
    }
    if !command.title.ends_with("· open test_0") || command.title.contains("refresh") {
        return Err(format!(
            "title must name the opened test: {}",
            command.title
        ));
    }
    if !lens_title_is_static_language_clean(&command.title) {
        return Err(format!("forbidden vocabulary: {}", command.title));
    }
    // Navigation only: no repair or actionability data on the wire.
    if target.get("input_identity").is_some() || target.get("repair").is_some() {
        return Err(format!("client-side target must stay minimal: {target}"));
    }
    Ok(())
}

#[test]
fn lens_click_uses_server_navigation_for_show_document_clients() -> Result<(), String> {
    let root = navigation_root("show")?;
    let mut snapshot = make_snapshot_with_findings(
        root_str(&root)?,
        vec![make_finding(
            "src/lib.rs",
            10,
            ExposureClass::WeaklyExposed,
            1,
            None,
        )],
    );
    let config = crate::lsp::config::LspAnalysisConfig::default();
    snapshot.input_identity = Some(
        crate::lsp::input_identity::LspAnalysisInputIdentity::from_refresh_inputs(
            root.clone(),
            7,
            &config,
        ),
    );
    let client = navigating_client(&[], true)?;
    let command = only_lens(&snapshot, "src/lib.rs", &client)?;
    if command.command != SHOW_RELATED_TEST_COMMAND {
        return Err(format!(
            "expected server navigation, got {}",
            command.command
        ));
    }
    let bound = target_of(&command)?
        .get("input_identity")
        .and_then(|value| value.as_str())
        .map(str::to_string);
    if bound != snapshot.input_identity_id() || bound.is_none() {
        return Err("server navigation must bind the snapshot input identity".to_string());
    }
    // Without an identity the server route cannot bind: refresh, not a stale target.
    snapshot.input_identity = None;
    let fallback = only_lens(&snapshot, "src/lib.rs", &client)?;
    if fallback.command != REFRESH_COMMAND || fallback.arguments.is_some() {
        return Err(format!("unbound snapshot must refresh: {fallback:?}"));
    }
    Ok(())
}

#[test]
fn lens_click_falls_back_to_refresh_without_an_honest_target() -> Result<(), String> {
    let root = navigation_root("fallback")?;
    let root_text = root_str(&root)?;
    let navigating = navigating_client(&[OPEN_RELATED_TEST_COMMAND], true)?;
    let refreshes = |snapshot: &AnalysisSnapshot,
                     client: &ClientFeatureProfile,
                     label: &str|
     -> Result<(), String> {
        let command = only_lens(snapshot, "src/lib.rs", client)?;
        if command.command != REFRESH_COMMAND || command.arguments.is_some() {
            return Err(format!("{label} must refresh, got {command:?}"));
        }
        if !command.title.ends_with("· refresh saved workspace") {
            return Err(format!("{label} lost the refresh title: {}", command.title));
        }
        Ok(())
    };
    let case = |class, tests| {
        make_snapshot_with_findings(
            root_text,
            vec![make_finding("src/lib.rs", 10, class, tests, None)],
        )
    };
    refreshes(
        &case(ExposureClass::ReachableUnrevealed, 0),
        &navigating,
        "no related tests",
    )?;
    // No static path never navigates, even if related tests are listed.
    refreshes(
        &case(ExposureClass::NoStaticPath, 2),
        &navigating,
        "no_static_path",
    )?;
    // A related test outside the workspace root is never a target.
    let mut outside = exposed_finding(1);
    outside.related_tests[0].file = PathBuf::from("/elsewhere/tests/lib.rs");
    refreshes(
        &make_snapshot_with_findings(root_text, vec![outside]),
        &navigating,
        "outside-root test",
    )?;
    // A deleted test file keeps refresh (the file must still exist).
    let mut gone = exposed_finding(1);
    gone.related_tests[0].file = PathBuf::from("tests/deleted.rs");
    refreshes(
        &make_snapshot_with_findings(root_text, vec![gone]),
        &navigating,
        "deleted test file",
    )?;
    // A generic client that advertised neither route keeps refresh.
    refreshes(
        &case(ExposureClass::Exposed, 2),
        &ClientFeatureProfile::unsupported(),
        "generic client",
    )?;
    // Parse-failed file: related tests are unknown, so nothing to open.
    let parse_failed = snapshot_with_parse_failure_limitation(
        root_text,
        vec![exposed_finding(2)],
        language_adapter_producer_failure_limitation("src/lib.rs")?,
    )?;
    refreshes(&parse_failed, &navigating, "parse-failed file")
}

#[test]
fn lens_click_prefers_a_strong_oracle_then_the_best_confidence() -> Result<(), String> {
    let root = navigation_root("select")?;
    let client = navigating_client(&[OPEN_RELATED_TEST_COMMAND], false)?;
    let opened = |finding: Finding| -> Result<String, String> {
        let snapshot = make_snapshot_with_findings(root_str(&root)?, vec![finding]);
        let command = only_lens(&snapshot, "src/lib.rs", &client)?;
        target_of(&command)?
            .get("test_name")
            .and_then(|name| name.as_str())
            .map(str::to_string)
            .ok_or_else(|| "target lost its test name".to_string())
    };
    // Strong beats an earlier-listed weak test.
    let mut strong = exposed_finding(3);
    strong.related_tests[2].oracle_strength = OracleStrength::Strong;
    if opened(strong)? != "test_2" {
        return Err("a strong-oracle test must be opened over the first listed".to_string());
    }
    // Without a strong test the highest relation confidence wins, not order.
    let mut ranked = exposed_finding(3);
    ranked.related_tests[0].relation_confidence = Some(RelationConfidence::Low);
    ranked.related_tests[1].relation_confidence = Some(RelationConfidence::Opaque);
    ranked.related_tests[2].relation_confidence = Some(RelationConfidence::High);
    if opened(ranked)? != "test_2" {
        return Err("the highest-confidence test must be opened".to_string());
    }
    Ok(())
}

#[test]
fn lens_click_never_opens_a_proximity_only_test_over_a_calling_one() -> Result<(), String> {
    // #5354: a same-file test with a strong oracle on other code is not
    // where the change is checked; the test that calls the owner is.
    let root = navigation_root("proximity")?;
    let client = navigating_client(&[OPEN_RELATED_TEST_COMMAND], false)?;
    let mut finding = exposed_finding(2);
    finding.related_tests[0].oracle_strength = OracleStrength::Strong;
    finding.related_tests[0].relation_reason = Some(crate::domain::RelationReason::SameTestFile);
    finding.related_tests[1].relation_reason = Some(crate::domain::RelationReason::DirectOwnerCall);
    let snapshot = make_snapshot_with_findings(root_str(&root)?, vec![finding.clone()]);
    let command = only_lens(&snapshot, "src/lib.rs", &client)?;
    let opened = target_of(&command)?
        .get("test_name")
        .and_then(|name| name.as_str())
        .map(str::to_string);
    if opened.as_deref() != Some("test_1") {
        return Err(format!("expected the calling test_1, opened {opened:?}"));
    }
    // With only the proximity row left there is no honest target.
    finding.related_tests.truncate(1);
    let snapshot = make_snapshot_with_findings(root_str(&root)?, vec![finding]);
    let command = only_lens(&snapshot, "src/lib.rs", &client)?;
    if command.command == OPEN_RELATED_TEST_COMMAND {
        return Err("a proximity-only test must not be a lens target".to_string());
    }
    Ok(())
}

#[test]
fn lens_click_joins_a_relative_test_file_to_the_workspace_root() -> Result<(), String> {
    let root = navigation_root("relative")?;
    let mut finding = exposed_finding(1);
    finding.related_tests[0].file = PathBuf::from("tests/other.rs");
    let snapshot = make_snapshot_with_findings(root_str(&root)?, vec![finding]);
    let client = navigating_client(&[OPEN_RELATED_TEST_COMMAND], false)?;
    let command = only_lens(&snapshot, "src/lib.rs", &client)?;
    let expected = file_uri_for_path(&root.join("tests/other.rs"))
        .map_err(|err| format!("uri failed: {err}"))?;
    let uri = target_of(&command)?.get("uri").and_then(|v| v.as_str());
    if uri != Some(expected.as_str()) {
        return Err(format!("relative path was not rooted: {uri:?}"));
    }
    Ok(())
}

#[test]
fn lens_click_preview_tier_findings_navigate_with_the_softened_title() -> Result<(), String> {
    let root = navigation_root("preview")?;
    let finding = make_finding(
        "src/lib.rs",
        10,
        ExposureClass::WeaklyExposed,
        1,
        Some(LanguageStatus::Preview),
    );
    let snapshot = make_snapshot_with_findings(root_str(&root)?, vec![finding]);
    let client = navigating_client(&[OPEN_RELATED_TEST_COMMAND], false)?;
    let command = only_lens(&snapshot, "src/lib.rs", &client)?;
    if command.command != OPEN_RELATED_TEST_COMMAND || !command.title.starts_with("preview:") {
        return Err(format!("preview lens must navigate softly: {command:?}"));
    }
    Ok(())
}

#[test]
fn lens_title_names_a_sanitized_bounded_test_or_a_neutral_stand_in() -> Result<(), String> {
    let root = navigation_root("label")?;
    let client = navigating_client(&[OPEN_RELATED_TEST_COMMAND], false)?;
    let title_for = |name: &str| -> Result<(String, String), String> {
        let mut finding = exposed_finding(1);
        finding.related_tests[0].name = name.to_string();
        let snapshot = make_snapshot_with_findings(root_str(&root)?, vec![finding]);
        let command = only_lens(&snapshot, "src/lib.rs", &client)?;
        let target_name = target_of(&command)?
            .get("test_name")
            .and_then(|n| n.as_str())
            .unwrap_or_default()
            .to_string();
        Ok((command.title, target_name))
    };
    let (title, target_name) = title_for("test_a\n\t  b\r\nc")?;
    if !title.ends_with("· open test_a b c") || title.contains(['\n', '\r', '\t']) {
        return Err(format!("whitespace and controls must collapse: {title:?}"));
    }
    if target_name != "test_a\n\t  b\r\nc" {
        return Err("sanitising the title must not change the target".to_string());
    }
    let long = "t".repeat(200);
    let (title, _) = title_for(&long)?;
    let label = title.rsplit("· open ").next().unwrap_or_default();
    if !label.ends_with('…') || label.chars().count() > LENS_TEST_NAME_MAX_CHARS + 1 {
        return Err(format!("a long name must be cut with an ellipsis: {label}"));
    }
    for name in ["test_passing_case", "covered_branch", "Test_Killed_Path"] {
        let (title, target_name) = title_for(name)?;
        if !title.ends_with("· open related test") || target_name != name {
            return Err(format!("{name} must use the neutral label, got {title}"));
        }
        if !lens_title_is_static_language_clean(&title.to_lowercase()) {
            return Err(format!("forbidden vocabulary leaked: {title}"));
        }
    }
    Ok(())
}

#[test]
fn lens_dedup_keeps_distinct_targets_and_collapses_identical_rows() -> Result<(), String> {
    let root = navigation_root("dedup")?;
    let client = navigating_client(&[OPEN_RELATED_TEST_COMMAND], false)?;
    // Same test name in different files on one row: same title, different
    // target. Both lenses stay so neither click lands on an arbitrary file.
    let mut first = exposed_finding(1);
    first.related_tests[0].name = "shared".to_string();
    let mut second = first.clone();
    second.id = format!("{}-b", first.id);
    second.related_tests[0].file = PathBuf::from("tests/other.rs");
    let snapshot = make_snapshot_with_findings(root_str(&root)?, vec![first.clone(), second]);
    let lenses = lenses_for(&snapshot, "src/lib.rs", &client)?;
    if lenses.len() != 2 {
        return Err(format!(
            "distinct targets must not collapse: {} lenses",
            lenses.len()
        ));
    }
    // Two findings on one row that resolve to the same target and title collapse.
    let mut twin = first.clone();
    twin.id = format!("{}-c", first.id);
    let snapshot = make_snapshot_with_findings(root_str(&root)?, vec![first, twin]);
    let lenses = lenses_for(&snapshot, "src/lib.rs", &client)?;
    if lenses.len() != 1 {
        return Err(format!(
            "identical rows must collapse: {} lenses",
            lenses.len()
        ));
    }
    Ok(())
}

#[test]
fn lens_view_identity_tracks_the_navigation_target() -> Result<(), String> {
    let root = navigation_root("identity")?;
    let first = exposed_finding(2);
    let mut second = first.clone();
    second.related_tests[0].name = "other_test".to_string();
    let a = lens_view_identity(&make_snapshot_with_findings(root_str(&root)?, vec![first]));
    let b = lens_view_identity(&make_snapshot_with_findings(root_str(&root)?, vec![second]));
    if a == b {
        return Err("a changed navigation target must change the lens view".to_string());
    }
    Ok(())
}

#[test]
fn code_lens_response_static_language_clean() -> Result<(), String> {
    let root = "/workspace";
    let classes: &[(ExposureClass, usize)] = &[
        (ExposureClass::Exposed, 3),
        (ExposureClass::WeaklyExposed, 1),
        (ExposureClass::ReachableUnrevealed, 2),
        (ExposureClass::NoStaticPath, 0),
        (ExposureClass::InfectionUnknown, 1),
        (ExposureClass::PropagationUnknown, 0),
        (ExposureClass::StaticUnknown, 0),
    ];
    for (i, (class, count)) in classes.iter().enumerate() {
        let finding = make_finding(&format!("src/file{i}.rs"), 10, class.clone(), *count, None);
        let snapshot = make_snapshot_with_findings(root, vec![finding]);
        let uri = parse_uri(&format!("file:///workspace/src/file{i}.rs"))?;
        let lenses =
            code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported());
        for lens in &lenses {
            if let Some(cmd) = &lens.command
                && !lens_title_is_static_language_clean(&cmd.title)
            {
                return Err(format!(
                    "forbidden vocab in lens title for class {:?}: {}",
                    class.as_str(),
                    cmd.title
                ));
            }
        }
    }
    // Also check preview tier.
    let preview_finding = make_finding(
        "src/preview.ts",
        5,
        ExposureClass::Exposed,
        1,
        Some(LanguageStatus::Preview),
    );
    let snapshot = make_snapshot_with_findings(root, vec![preview_finding]);
    let uri = parse_uri("file:///workspace/src/preview.ts")?;
    let lenses = code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported());
    for lens in &lenses {
        if let Some(cmd) = &lens.command
            && !lens_title_is_static_language_clean(&cmd.title)
        {
            return Err(format!(
                "forbidden vocab in preview lens title: {}",
                cmd.title
            ));
        }
    }
    Ok(())
}

#[test]
fn parse_failed_file_lens_title_is_honest_not_zero_related_tests() -> Result<(), String> {
    let finding = make_finding("src/lib.rs", 10, ExposureClass::WeaklyExposed, 0, None);
    let limitation = language_adapter_producer_failure_limitation("src/lib.rs")?;
    let snapshot = snapshot_with_parse_failure_limitation("/workspace", vec![finding], limitation)?;
    let uri = parse_uri("file:///workspace/src/lib.rs")?;
    let lenses = code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported());
    let title = lenses
        .first()
        .and_then(|lens| lens.command.as_ref())
        .map(|command| command.title.clone())
        .ok_or("expected one parse-failed lens")?;
    if title.contains("no related tests found") {
        return Err(format!(
            "parse-failed file must not claim no related tests found: {title}"
        ));
    }
    if !title.contains("did not parse") {
        return Err(format!(
            "parse-failed file lens must cite parse failure: {title}"
        ));
    }
    Ok(())
}

#[test]
fn parse_failure_lens_identity_is_one_file_marker() -> Result<(), String> {
    let first = make_finding("src/lib.rs", 10, ExposureClass::WeaklyExposed, 0, None);
    let second = make_finding("src/lib.rs", 20, ExposureClass::Exposed, 3, None);
    let limitation = language_adapter_producer_failure_limitation("src/lib.rs")?;
    let mut snapshot =
        snapshot_with_parse_failure_limitation("/workspace", vec![first, second], limitation)?;
    let identity = lens_view_identity(&snapshot);
    assert_eq!(identity.rows(), vec![0]);
    let uri = parse_uri("file:///workspace/src/lib.rs")?;
    assert!(lens_findings_at_line(&uri, &snapshot, 0).is_empty());
    snapshot.findings.reverse();
    snapshot.findings[0].related_tests.clear();
    assert_eq!(identity, lens_view_identity(&snapshot));
    snapshot.analysis_outcome = None;
    assert_ne!(identity, lens_view_identity(&snapshot));
    Ok(())
}

#[test]
fn parse_failed_limitation_on_other_file_leaves_lens_unchanged() -> Result<(), String> {
    let finding = make_finding("src/lib.rs", 10, ExposureClass::WeaklyExposed, 0, None);
    let limitation = language_adapter_producer_failure_limitation("src/other.rs")?;
    let snapshot = snapshot_with_parse_failure_limitation("/workspace", vec![finding], limitation)?;
    let uri = parse_uri("file:///workspace/src/lib.rs")?;
    let lenses = code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported());
    let title = lenses
        .first()
        .and_then(|lens| lens.command.as_ref())
        .map(|command| command.title.clone())
        .ok_or("expected one lens")?;
    if !title.contains("no related tests found") {
        return Err(format!(
            "limitation on another file must not change src/lib.rs lens: {title}"
        ));
    }
    Ok(())
}

#[test]
fn parse_failed_lens_unchanged_for_non_matching_limitation() -> Result<(), String> {
    let finding = make_finding("src/lib.rs", 10, ExposureClass::WeaklyExposed, 0, None);
    let recovery = AnalysisRecovery::new(
        AnalysisRecoveryKind::InspectFailure,
        "Inspect the typed limitation before retrying.",
    )?;
    let wrong_stage = AnalysisLimitation::new(
        AnalysisLimitationKind::ProducerFailure,
        AnalysisStage::DiffParse,
        recovery.clone(),
    )
    .with_path("src/lib.rs")?;
    let snapshot_wrong_stage =
        snapshot_with_parse_failure_limitation("/workspace", vec![finding.clone()], wrong_stage)?;
    let wrong_kind = AnalysisLimitation::new(
        AnalysisLimitationKind::ProducerTimeout,
        AnalysisStage::LanguageAdapter,
        recovery,
    )
    .with_path("src/lib.rs")?;
    let snapshot_wrong_kind =
        snapshot_with_parse_failure_limitation("/workspace", vec![finding], wrong_kind)?;
    let uri = parse_uri("file:///workspace/src/lib.rs")?;
    for snapshot in [snapshot_wrong_stage, snapshot_wrong_kind] {
        let lenses =
            code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported());
        let title = lenses
            .first()
            .and_then(|lens| lens.command.as_ref())
            .map(|command| command.title.clone())
            .ok_or("expected one lens")?;
        if !title.contains("no related tests found") {
            return Err(format!(
                "non-matching limitation must keep zero-count lens: {title}"
            ));
        }
    }
    Ok(())
}

#[test]
fn nesting_declined_file_gets_its_own_lens_title_and_real_parse_failure_keeps_its_own()
-> Result<(), String> {
    let title_for = |recovery_text: &str| -> Result<String, String> {
        let finding = make_finding("src/lib.rs", 10, ExposureClass::WeaklyExposed, 0, None);
        let limitation = AnalysisLimitation::new(
            AnalysisLimitationKind::ProducerFailure,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(AnalysisRecoveryKind::InspectFailure, recovery_text)?,
        )
        .with_path("src/lib.rs")?;
        let snapshot =
            snapshot_with_parse_failure_limitation("/workspace", vec![finding], limitation)?;
        let uri = parse_uri("file:///workspace/src/lib.rs")?;
        code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported())
            .first()
            .and_then(|lens| lens.command.as_ref())
            .map(|command| command.title.clone())
            .ok_or_else(|| "expected one lens".to_string())
    };
    let nesting = title_for(crate::analysis_outcome::RUST_NESTING_BUDGET_RECOVERY)?;
    assert!(nesting.contains(NESTING_BUDGET_LENS_TITLE), "{nesting}");
    assert!(!nesting.contains("syntax error"), "{nesting}");
    let parse = title_for(crate::analysis_outcome::RUST_PARSE_FAILURE_RECOVERY)?;
    assert!(parse.contains(PARSE_FAILED_LENS_TITLE), "{parse}");
    assert!(lens_title_is_static_language_clean(
        NESTING_BUDGET_LENS_TITLE
    ));
    Ok(())
}

#[test]
fn real_parse_failure_wins_over_a_nesting_decline_on_the_same_path_in_either_order()
-> Result<(), String> {
    let limitation = |text: &str| -> Result<AnalysisLimitation, String> {
        AnalysisLimitation::new(
            AnalysisLimitationKind::ProducerFailure,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(AnalysisRecoveryKind::InspectFailure, text)?,
        )
        .with_path("src/lib.rs")
    };
    let nesting = crate::analysis_outcome::RUST_NESTING_BUDGET_RECOVERY;
    let parse = crate::analysis_outcome::RUST_PARSE_FAILURE_RECOVERY;
    for order in [[nesting, parse], [parse, nesting]] {
        let finding = make_finding("src/lib.rs", 10, ExposureClass::WeaklyExposed, 0, None);
        let mut snapshot = snapshot_with_parse_failure_limitation(
            "/workspace",
            vec![finding],
            limitation(order[0])?,
        )?;
        let outcome = snapshot
            .analysis_outcome
            .as_mut()
            .ok_or("outcome must be present")?;
        outcome.limitations.push(limitation(order[1])?);
        assert!(
            !super::super::diagnostics::file_parse_failure_is_nesting_budget(
                &snapshot.root,
                std::path::Path::new("src/lib.rs"),
                snapshot.analysis_outcome.as_ref(),
            ),
            "{order:?}"
        );
        let uri = parse_uri("file:///workspace/src/lib.rs")?;
        let title = code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported())
            .first()
            .and_then(|lens| lens.command.as_ref())
            .map(|command| command.title.clone())
            .ok_or("expected one lens")?;
        assert!(
            title.contains(PARSE_FAILED_LENS_TITLE),
            "{order:?}: {title}"
        );
    }
    Ok(())
}

#[test]
fn nesting_budget_recovery_is_named_but_lookalike_text_is_not() -> Result<(), String> {
    // #13660: the nesting-budget decline has its own recovery text; the
    // editor still discloses the file, but only on exact producer text.
    let limitation = |text: &str| -> Result<AnalysisLimitation, String> {
        AnalysisLimitation::new(
            AnalysisLimitationKind::ProducerFailure,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(AnalysisRecoveryKind::InspectFailure, text)?,
        )
        .with_path("src/lib.rs")
    };
    let named = |text: &str| -> Result<bool, String> {
        Ok(super::super::diagnostics::limitation_is_file_parse_failure(
            &limitation(text)?,
        ))
    };
    assert!(named(
        crate::analysis_outcome::RUST_NESTING_BUDGET_RECOVERY
    )?);
    assert!(named(crate::analysis_outcome::RUST_PARSE_FAILURE_RECOVERY)?);
    assert_ne!(
        crate::analysis_outcome::RUST_NESTING_BUDGET_RECOVERY,
        crate::analysis_outcome::RUST_PARSE_FAILURE_RECOVERY
    );
    assert!(!crate::analysis_outcome::RUST_NESTING_BUDGET_RECOVERY.contains("parses as Rust"));
    assert!(!named("Split the expression below the nesting budget.")?);
    Ok(())
}

#[test]
fn per_file_producer_failure_that_is_not_a_parse_failure_keeps_the_lens() -> Result<(), String> {
    // `classification_incomplete`: a per-file language-adapter failure that
    // is an internal error, not a parse failure (#11799).
    let finding = make_finding("src/lib.rs", 10, ExposureClass::WeaklyExposed, 0, None);
    let recovery = AnalysisRecovery::new(
        AnalysisRecoveryKind::InspectFailure,
        "Report the failure with the file and diff, then re-run.",
    )?;
    let limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::ProducerFailure,
        AnalysisStage::LanguageAdapter,
        recovery,
    )
    .with_path("src/lib.rs")?;
    let snapshot = snapshot_with_parse_failure_limitation("/workspace", vec![finding], limitation)?;
    let uri = parse_uri("file:///workspace/src/lib.rs")?;
    let title = code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported())
        .first()
        .and_then(|lens| lens.command.as_ref())
        .map(|command| command.title.clone())
        .ok_or("expected one lens")?;
    if title.contains("did not parse") {
        return Err(format!(
            "not a parse failure, lens must not say so: {title}"
        ));
    }
    let origins = crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default();
    let diagnostics = super::super::diagnostics::finding_diagnostics_by_uri_with_profile(
        &snapshot.root,
        &snapshot.findings,
        &crate::config::SeverityConfig::default(),
        false,
        super::super::diagnostics::FindingDiagnosticProjection::new(
            crate::config::LspDiagnosticProfile::Full,
            &tower_lsp_server::ls_types::PositionEncodingKind::UTF16,
            &origins,
        )
        .with_analysis_outcome(snapshot.analysis_outcome.as_ref()),
    )?;
    if diagnostics.values().map(Vec::len).sum::<usize>() != 1 {
        return Err("a non-parse limitation must not withhold the finding diagnostic".into());
    }
    Ok(())
}

#[test]
fn parse_failed_lens_title_is_static_language_clean() -> Result<(), String> {
    if !lens_title_is_static_language_clean(PARSE_FAILED_LENS_TITLE) {
        return Err(format!(
            "parse-failed lens title must pass static-language guard: {PARSE_FAILED_LENS_TITLE}"
        ));
    }
    Ok(())
}

#[test]
fn base_deleted_findings_get_no_code_lens() -> Result<(), String> {
    // #3282: a lens anchors an advisory at the finding's recorded line.
    // A base-deleted finding's recorded coordinate is the projected
    // new-side line (the #3212 incident shape — base line 29 against
    // a 13-line candidate), so pinning a lens there presents
    // deleted-side evidence at an impossible candidate position with
    // no revision marker. Candidate-actionable eligibility gates the
    // lens exactly as it gates diagnostics and annotations
    // (RIPR-SPEC-0152).
    let uri = parse_uri("file:///ws/src/lib.rs")?;
    let mut deleted = make_finding("src/lib.rs", 29, ExposureClass::NoStaticPath, 1, None);
    deleted.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    let current = make_finding("src/lib.rs", 3, ExposureClass::NoStaticPath, 1, None);
    let snapshot = make_snapshot_with_findings("/ws", vec![deleted, current]);
    let lenses = code_lens_response(&uri, Some(&snapshot), &ClientFeatureProfile::unsupported());
    let lines: Vec<u32> = lenses.iter().map(|lens| lens.range.start.line).collect();
    assert!(
        !lines.contains(&(29 - 1)),
        "base_deleted finding must not receive a lens at its projected coordinate: {lines:?}"
    );
    assert!(
        lines.contains(&(3 - 1)),
        "the candidate-current twin keeps its lens: {lines:?}"
    );
    Ok(())
}
