#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::app::{CheckOutput, Mode};
use crate::config::RiprConfig;
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, DiscriminatorShape, ExposureClass, Finding,
    LanguageId, LanguageStatus, MissingDiscriminatorFact, OracleKind, OracleStrength, OwnerKind,
    Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence, SourceLocation,
    StageEvidence, StageState, Summary, SymbolId,
};
use crate::output::github::render_with_config as github_render_with_config;
use crate::output::human::render_with_config as human_render_with_config;
use crate::output::json::render_with_config as json_render_with_config;
use crate::output::sarif::render_findings_sarif;
use crate::output::suppressions::SuppressionEntry;
use std::path::PathBuf;

#[test]
fn limited_journey_names_the_edge_and_does_not_prescribe_tests_to_close_it() {
    let mut finding = complete_ts_finding();
    finding.language = Some(LanguageId::Rust);
    finding.language_status = None;
    finding.static_limit_kind = Some(crate::domain::StaticLimitKind::RustTransitiveReachUnresolved);
    finding.evidence = vec![
        "limitation_first_unresolved_edge: entry `parse_duration` -> owner `parse_unit` through a transitive Rust helper path".to_string(),
        "limitation_analyzer_route: analysis/rust-public-api-transitive-reach".to_string(),
        "limitation_helper_boundary: private helper `parse_unit` behind public entry point `parse_duration`; candidate path only".to_string(),
    ];
    finding.recommended_next_step = Some("add a direct test for parse_unit".to_string());
    let step = reconcile_next_step(&finding);
    assert!(
        step.contains("Tests through the public API cannot close this static-analysis limitation"),
        "{step}"
    );
    assert!(
        step.contains("entry `parse_duration` -> owner `parse_unit`"),
        "{step}"
    );
    // The internal route id stays in the structured limitation fields,
    // not in the plain-words next step (#15309).
    assert!(!step.contains("analysis/"), "{step}");
    assert!(!step.contains("Route analyzer work"), "{step}");
    assert!(step.contains("private helper `parse_unit`"), "{step}");
    assert!(!step.contains("add a direct test"), "{step}");
    finding.static_limit_kind =
        Some(crate::domain::StaticLimitKind::RustValuePropagationUnresolved);
    assert_eq!(
        reconcile_next_step(&finding),
        "add a direct test for parse_unit"
    );
    finding.static_limit_kind = None;
    assert_eq!(
        reconcile_next_step(&finding),
        "add a direct test for parse_unit"
    );
}

fn helper_path_finding(kind: crate::domain::StaticLimitKind, route: Option<&str>) -> Finding {
    let mut finding = complete_ts_finding();
    finding.language = Some(LanguageId::Rust);
    finding.language_status = None;
    finding.static_limit_kind = Some(kind);
    finding.evidence = vec![
        "limitation_first_unresolved_edge: entry `try_quote` -> owner `double_quoted_ok` through a transitive Rust helper path".to_string(),
    ];
    finding.evidence.extend(route.map(str::to_string));
    finding.recommended_next_step = Some("add a direct test".to_string());
    finding
}

const DIRECT_ROUTE: &str = "limitation_direct_test_route: `double_quoted_ok` is declared in src/bytes.rs, where the test `quotes` already lives";

#[test]
fn a_partial_search_keeps_its_rerun_advice() {
    let mut finding = helper_path_finding(
        crate::domain::StaticLimitKind::RustTransitiveReachUnresolved,
        Some("limitation_analyzer_route: analysis/workspace/select"),
    );
    finding.class = ExposureClass::StaticUnknown;
    finding.ripr.reach = StageEvidence::new(StageState::Unknown, Confidence::Low, "search stopped");
    finding.related_tests.clear();
    finding.activation.missing_discriminators.clear();
    finding.missing = vec!["The search left possible callers outside the index.".to_string()];
    let rerun = "Raise RIPR_DIFF_NARROW_INDEX_FILES to search more files.";
    finding.recommended_next_step = Some(rerun.to_string());
    assert_eq!(reconcile_next_step(&finding), rerun);
    assert!(!tests_cannot_close_limitation(&finding));
    let mut output = check_output_for(finding.clone());
    output.summary = crate::analysis::summary::summarize_findings(1, &output.findings);
    let config = RiprConfig::default();
    for text in [
        human_render_with_config(&output, &config),
        crate::output::human::render_full_with_config(&output, &config),
    ] {
        let text = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        assert!(text.contains("ripr_diff_narrow_index_files"), "{text}");
        assert!(text.contains("rerun with a wider index"), "{text}");
        assert!(!text.contains("call the changed owner directly"), "{text}");
        assert!(
            !text.contains("tests through the public api cannot close"),
            "{text}"
        );
    }
    for class in [
        ExposureClass::InfectionUnknown,
        ExposureClass::ReachableUnrevealed,
        ExposureClass::WeaklyExposed,
    ] {
        finding.class = class;
        finding.ripr.reach.state = StageState::Weak;
        let mut output = check_output_for(finding.clone());
        output.summary = crate::analysis::summary::summarize_findings(1, &output.findings);
        let text = human_render_with_config(&output, &config);
        assert!(text.contains("Analyzer limit: The search left"), "{text}");
        assert!(!text.contains("Missing check:"), "{text}");
    }
}

#[test]
fn a_test_in_the_owners_file_gets_the_direct_test_route() {
    // #18998: `double_quoted_ok` is private, yet a test beside the one that
    // reaches `try_quote` can call it, and ripr reads that call.
    let finding = helper_path_finding(
        crate::domain::StaticLimitKind::RustTransitiveReachUnresolved,
        Some(DIRECT_ROUTE),
    );
    assert_eq!(
        reconcile_next_step(&finding),
        "ripr cannot trace entry `try_quote` -> owner `double_quoted_ok` through a transitive Rust helper path, so it cannot tell whether the existing tests notice this change. `double_quoted_ok` is declared in src/bytes.rs, where the test `quotes` already lives: a test there that calls it directly and asserts its result is one ripr can read. Inspect the existing assertions first; this limitation does not establish a missing test."
    );
}

#[test]
fn a_step_that_names_the_test_file_is_printed_as_written() {
    // #21363: the producer's sentence wins over the edge wording, which names
    // no test.
    use crate::domain::StaticLimitKind::RustTransitiveReachUnresolved;
    let step = "No test is seen calling `double_quoted_ok` directly, but `src/bytes.rs` uses `try_quote`, and ripr matched calls from `try_quote` to `double_quoted_ok` by name only. ripr cannot tell whether that test would notice this change. Read `quotes` (line 9). If it would not fail when this line is wrong, add a test that would.";
    for (route, rest) in [
        (None, " This limitation does not establish a missing test."),
        (
            Some(DIRECT_ROUTE),
            " `double_quoted_ok` is declared in src/bytes.rs, where the test `quotes` already lives: a test there that calls it directly and asserts its result is one ripr can read. This limitation does not establish a missing test.",
        ),
    ] {
        let mut finding = helper_path_finding(RustTransitiveReachUnresolved, route);
        finding.recommended_next_step = Some(step.to_string());
        assert_eq!(reconcile_next_step(&finding), format!("{step}{rest}"));
    }
}

#[test]
fn without_a_recorded_direct_route_the_limit_wording_stays() {
    use crate::domain::StaticLimitKind::{
        RustIntegrationPublicApiPathUnresolved, RustTransitiveReachUnresolved,
    };
    for (kind, route) in [
        (RustTransitiveReachUnresolved, None),
        // The integration public-API limit keeps its wording.
        (RustIntegrationPublicApiPathUnresolved, Some(DIRECT_ROUTE)),
    ] {
        let step = reconcile_next_step(&helper_path_finding(kind, route));
        assert!(
            step.starts_with(
                "Tests through the public API cannot close this static-analysis limitation"
            ),
            "{route:?}: {step}"
        );
    }
}

#[test]
fn proc_macro_abstention_keeps_its_own_next_step_over_the_helper_path() {
    let mut finding = complete_ts_finding();
    finding.language = Some(LanguageId::Rust);
    finding.language_status = None;
    finding.static_limit_kind = Some(crate::domain::StaticLimitKind::RustTransitiveReachUnresolved);
    finding.evidence = vec![
        "limitation_first_unresolved_edge: entry `derive_error` -> owner `check` through a transitive Rust helper path".to_string(),
        "proc_macro_expansion: changed code is in a proc-macro crate; tests reach it through derive or attribute expansion".to_string(),
    ];
    finding.recommended_next_step = Some("This is proc-macro code".to_string());
    assert_eq!(unresolved_edge_guidance(&finding), None);
    assert_eq!(reconcile_next_step(&finding), "This is proc-macro code");
}

#[test]
fn limited_journey_absent_next_step_stays_absent_with_a_typed_edge() {
    let mut finding = complete_ts_finding();
    finding.language = Some(LanguageId::Rust);
    finding.language_status = None;
    finding.static_limit_kind = Some(crate::domain::StaticLimitKind::RustTransitiveReachUnresolved);
    finding.evidence =
        vec!["limitation_first_unresolved_edge: entry `outer` -> owner `inner`".to_string()];
    finding.recommended_next_step = None;
    assert_eq!(unresolved_edge_guidance(&finding), None);
    assert_eq!(reconcile_next_step(&finding), "");
    let output = check_output_for(finding);
    let config = RiprConfig::default();
    let human = human_render_with_config(&output, &config);
    let json = json_render_with_config(&output, &config, None);
    assert!(
        !human
            .contains("Tests through the public API cannot close this static-analysis limitation"),
        "{human}"
    );
    assert!(
        !json.contains("Tests through the public API cannot close this static-analysis limitation"),
        "{json}"
    );
    assert!(json.contains("\"recommended_next_step\": \"\""), "{json}");
}

/// #22810: a Python finding stopped by a named analysis limit has no producer
/// step. JSON, SARIF and GitHub annotations name the same by-hand step as the
/// agent `stop=` line; the human view words it once, in `Safe next action`.
#[test]
fn a_python_limit_finding_names_the_by_hand_step_on_every_structured_surface() {
    let mut finding = complete_ts_finding();
    finding.language = Some(LanguageId::Python);
    finding.class = ExposureClass::StaticUnknown;
    finding.static_limit_kind = Some(crate::domain::StaticLimitKind::DecoratorIndirection);
    finding.recommended_next_step = None;
    let step = "an analysis limit (a decorator or framework wrapper in between) keeps ripr from judging whether a test notices this preview-language change, so no guided repair is offered; check by hand whether a test observes it";
    assert_eq!(python_limit_step(&finding).as_deref(), Some(step));
    assert_eq!(
        structured_next_step(&finding),
        format!("Python preview: {step}.")
    );
    assert_eq!(reconcile_next_step(&finding), "");
    let config = RiprConfig::default();
    let output = check_output_for(finding.clone());
    let json = json_render_with_config(&output, &config, None);
    assert_eq!(json.matches(step).count(), 2, "{json}");
    assert!(github_render_with_config(&output, &config).contains("an analysis limit (a decorator"));
    assert!(!human_render_with_config(&output, &config).contains(step));

    // A producer step, an exposed finding, another language, a line that is
    // gone and a finding without a named limit keep what they had.
    let mut own = finding.clone();
    own.recommended_next_step = Some("Inspect the related test inputs.".to_string());
    assert_eq!(
        structured_next_step(&own),
        "Inspect the related test inputs."
    );
    let mut exposed = finding.clone();
    exposed.class = ExposureClass::Exposed;
    let mut rust = finding.clone();
    rust.language = Some(LanguageId::Rust);
    let mut gone = finding.clone();
    gone.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    let mut unnamed = finding;
    unnamed.static_limit_kind = None;
    for other in [exposed, rust, gone, unnamed] {
        assert_eq!(structured_next_step(&other), "", "{:?}", other.class);
    }
}

// ── shared test fixture ────────────────────────────────────────────────────

fn complete_ts_finding() -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:src_discount.ts:typescript_preview:2396aec1".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:src_discount.ts:typescript_preview:2396aec1".to_string()),
            location: SourceLocation::new("src/discount.ts", 2, 1),
            owner: Some(SymbolId(
                "typescript:src/discount.ts::applyDiscount".to_string(),
            )),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("if (amount >= threshold) {".to_string()),
            expression: "if (amount >= threshold) {".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: StageEvidence::new(StageState::Yes, Confidence::Low, "1 related test"),
            infect: StageEvidence::new(
                StageState::Unknown,
                Confidence::Low,
                "TypeScript preview adapter does not yet model infection.",
            ),
            propagate: StageEvidence::new(
                StageState::Unknown,
                Confidence::Low,
                "TypeScript preview adapter does not yet model propagation.",
            ),
            reveal: RevealEvidence {
                observe: StageEvidence::new(StageState::Weak, Confidence::Low, "weak oracle"),
                discriminate: StageEvidence::new(
                    StageState::Weak,
                    Confidence::Low,
                    "weak discriminator",
                ),
            },
        },
        confidence: 0.4,
        evidence: vec![
            "owner: applyDiscount".to_string(),
            "gap_state: unknown".to_string(),
            "actionability_category: incomplete_repair_packet".to_string(),
            "why_not_actionable: TypeScript preview has owner, related-test, oracle, and probe evidence but lacks a complete repair packet contract".to_string(),
            "repair_route: project canonical TypeScript repair packet fields only after verify, receipt, evidence refs, and edit boundaries are available".to_string(),
            "evidence_needed_to_promote: canonical gap identity, repair kind, target test shape, related observer, verify command, receipt command, raw evidence refs, and edit constraints".to_string(),
            "raw_evidence_ref: leg=rust_seam;file=src/discount.ts;line=2;kind=typescript_preview_probe;source_id=probe:src_discount.ts:typescript_preview:2396aec1;owner=applyDiscount".to_string(),
            "typescript_package_root: .".to_string(),
            "typescript_workspace_root: .".to_string(),
            "typescript_framework_hint: jest".to_string(),
            "typescript_runner_hint: npm".to_string(),
            "typescript_package_confidence: high".to_string(),
            "typescript_verify_command: jest tests/discount.test.ts".to_string(),
            "typescript_oracle_observed: applyDiscount(100, 100)".to_string(),
            "typescript_repair_witness: applyDiscount = applyDiscount(100, 100)".to_string(),
            "typescript_oracle_expected: 50".to_string(),
            "typescript_oracle_confidence: high".to_string(),
            "typescript_oracle_evidence_ref: tests/discount.test.ts:3".to_string(),
            "missing_discriminator: amount == threshold".to_string(),
            "typescript_boundary_parameters: parameter=amount;index=0;operand=threshold;operand_index=1".to_string(),
        ],
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence {
            observed_values: Vec::new(),
            missing_discriminators: vec![MissingDiscriminatorFact {
                value: "amount == threshold".to_string(),
                reason:
                    "changed TypeScript equality-boundary at line 2 lacks a concrete preview discriminator"
                        .to_string(),
                flow_sink: None,
                                shape: DiscriminatorShape::Boundary,
                                drafted_boundary: None,
}],
        },
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: vec![RelatedTest {
            name: "applyDiscount applies discount when amount meets threshold".to_string(),
            file: PathBuf::from("tests/discount.test.ts"),
            line: 3,
            oracle_strength: OracleStrength::Weak,
            oracle_kind: OracleKind::RelationalCheck,
            oracle: Some("expect(result).toBeGreaterThan(50)".to_string()),
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }],
        recommended_next_step: Some(
            "TypeScript preview advisory: add or strengthen a focused assertion for the missing check `amount == threshold`; no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available.".to_string(),
        ),
        language: Some(LanguageId::TypeScript),
        language_status: Some(LanguageStatus::Preview),
        owner_kind: Some(OwnerKind::Function),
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

fn incomplete_ts_finding() -> Finding {
    let mut f = complete_ts_finding();
    // Remove the typescript_verify_command so the packet is incomplete
    // (the validator rejects it — this is the blocked case).
    f.evidence
        .retain(|l| !l.starts_with("typescript_verify_command:"));
    f.recommended_next_step = Some(
        "TypeScript preview advisory: add or strengthen a focused assertion; no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available.".to_string(),
    );
    f
}

fn check_output_for(finding: Finding) -> CheckOutput {
    CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Fast,
        root: PathBuf::from("."),
        base: None,
        summary: Summary::default(),
        findings: vec![finding],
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
        analysis_outcome: None,
        partial_scope: None,
        file_fact_cache: None,

        analyzed_revisions: None,
    }
}

// ── unit: reconcile_next_step ──────────────────────────────────────────────

/// Complete packet → contradictory tail replaced on ALL three surfaces.
#[test]
fn reconcile_next_step_complete_packet_strips_tail() {
    let finding = complete_ts_finding();
    let step = reconcile_next_step(&finding);
    assert!(
        step.contains("the repair packet is complete (advisory: `ripr context --at <finding-id>` prints it; `ripr repair` covers Rust files only)"),
        "complete packet must produce actionable step; got: {step}"
    );
    assert!(
        !step.contains("no actionable repair packet is emitted"),
        "complete packet must NOT contain blocked-case tail; got: {step}"
    );
}

/// #11905: a base-side finding gets the refusal, not the assertion advice,
/// and a candidate-current finding keeps its own step.
#[test]
fn reconcile_next_step_refuses_base_side_findings() {
    let mut finding = incomplete_ts_finding();
    let current = reconcile_next_step(&finding);
    for currentness in [
        crate::domain::SourceCurrentness::BaseDeleted,
        crate::domain::SourceCurrentness::MovedOrRenamed,
    ] {
        finding.source_currentness = currentness;
        let step = reconcile_next_step(&finding);
        assert!(
            step.starts_with("Not a candidate edit target") && step.contains(currentness.as_str()),
            "{step}"
        );
        assert!(!step.contains("no actionable repair packet"), "{step}");
    }
    finding.source_currentness = crate::domain::SourceCurrentness::CandidateCurrent;
    assert_eq!(reconcile_next_step(&finding), current);
    finding.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    finding.recommended_next_step = None;
    assert_eq!(reconcile_next_step(&finding), "");
}

/// Incomplete packet → blocked-state string preserved.
#[test]
fn reconcile_next_step_blocked_packet_preserves_disclosure() {
    let finding = incomplete_ts_finding();
    let step = reconcile_next_step(&finding);
    assert!(
        step.contains("no actionable repair packet is emitted"),
        "blocked packet must preserve blocked-state disclosure; got: {step}"
    );
    assert!(
        !step.contains("the repair packet is complete (advisory"),
        "blocked packet must NOT say actionable; got: {step}"
    );
}

#[test]
fn reconcile_next_step_none_returns_empty() {
    let mut finding = complete_ts_finding();
    finding.recommended_next_step = None;
    assert_eq!(reconcile_next_step(&finding), "");
}

// ── parity: all three surfaces agree ──────────────────────────────────────

/// PARITY TEST (RIPR-SPEC-0088 §PR8 / #1209): for a COMPLETE packet,
/// human, JSON, SARIF, GitHub, and LSP diagnostic must all produce the
/// SAME reconciled (actionable) next-step string — none may serialize
/// the raw blocked-case field directly.
///
/// This is the architectural enforcement test: if any renderer forks the
/// reconciliation logic or serializes the raw field, this test fails.
#[test]
fn next_step_parity_complete_packet_all_surfaces_agree() {
    let finding = complete_ts_finding();
    let expected = reconcile_next_step(&finding);
    assert!(
        expected.contains("the repair packet is complete (advisory: `ripr context --at <finding-id>` prints it; `ripr repair` covers Rust files only)"),
        "precondition: reconcile_next_step must produce actionable string; got: {expected}"
    );

    let output = check_output_for(finding);
    let config = RiprConfig::default();
    let no_suppressions: Vec<SuppressionEntry> = Vec::new();

    // Human surface
    // The human renderer wraps long Next step lines (#4323); compare on
    // collapsed whitespace so a wrap cannot hide or fake a phrase.
    let human = human_render_with_config(&output, &config)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        human.contains("the repair packet is complete (advisory: `ripr context --at <finding-id>` prints it; `ripr repair` covers Rust files only)"),
        "human surface must contain reconciled next-step.\nExpected: {expected}\nHuman output: {human}"
    );
    assert!(
        !human.contains("no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available"),
        "human surface must NOT contain blocked-case tail when packet is complete.\nHuman output: {human}"
    );

    // JSON surface
    let json_out = json_render_with_config(&output, &config, None);
    assert!(
        json_out.contains("the repair packet is complete (advisory: `ripr context --at <finding-id>` prints it; `ripr repair` covers Rust files only)"),
        "JSON surface must contain reconciled next-step.\nExpected: {expected}\nJSON output: {json_out}"
    );
    assert!(
        !json_out.contains("no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available"),
        "JSON surface must NOT contain blocked-case tail when packet is complete.\nJSON output: {json_out}"
    );

    // SARIF surface — parse the JSON and check suggested_next_action
    let sarif_out = render_findings_sarif(&output, &config, &no_suppressions);
    let sarif_parse = serde_json::from_str::<serde_json::Value>(&sarif_out);
    assert!(
        sarif_parse.is_ok(),
        "SARIF output must be valid JSON; got: {sarif_out}"
    );
    let sarif_value = sarif_parse.unwrap_or(serde_json::Value::Null);
    let sarif_result = &sarif_value["runs"][0]["results"][0];
    let sarif_action = sarif_result["properties"]["suggested_next_action"]
        .as_str()
        .unwrap_or("");
    assert_eq!(
        sarif_action, expected,
        "SARIF suggested_next_action must equal reconciled next-step.\nGot: {sarif_action}\nExpected: {expected}"
    );
    assert!(
        !sarif_action.contains("no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available"),
        "SARIF must NOT contain blocked-case tail when packet is complete; got: {sarif_action}"
    );

    // SARIF message.text is ALSO a machine-consumed surface: it embeds the
    // "Next step". It must carry the reconciled tail and NOT the blocked-case
    // string when the packet is complete (the gap that the first fix missed).
    let sarif_message = sarif_result["message"]["text"].as_str().unwrap_or("");
    assert!(
        sarif_message.contains("the repair packet is complete (advisory: `ripr context --at <finding-id>` prints it; `ripr repair` covers Rust files only)"),
        "SARIF message.text must contain reconciled next-step.\nExpected tail: {expected}\nMessage: {sarif_message}"
    );
    assert!(
        !sarif_message.contains("no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available"),
        "SARIF message.text must NOT contain blocked-case tail when packet is complete; got: {sarif_message}"
    );

    // Whole-document guard: ZERO occurrences of the blocked-case string
    // anywhere in the rendered SARIF for a complete packet.
    assert_eq!(
        sarif_out
            .matches("no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available")
            .count(),
        0,
        "complete packet must produce ZERO blocked-case strings anywhere in SARIF.\nSARIF: {sarif_out}"
    );

    // GitHub surface (fix for #1209): the ::warning/::notice annotation must
    // carry the reconciled next-step, not the raw blocked-case field.
    let github_out = github_render_with_config(&output, &config);
    assert!(
        github_out.contains("the repair packet is complete (advisory: `ripr context --at <finding-id>` prints it; `ripr repair` covers Rust files only)"),
        "GitHub surface must contain reconciled next-step.\nExpected: {expected}\nGitHub output: {github_out}"
    );
    assert_eq!(
        github_out
            .matches("no actionable repair packet is emitted until")
            .count(),
        0,
        "GitHub surface must produce ZERO blocked-case strings for complete packet.\nGitHub output: {github_out}"
    );
}

/// PARITY TEST: for an INCOMPLETE (blocked) packet, human, JSON, SARIF,
/// GitHub, and LSP diagnostic must ALL preserve the blocked-state
/// disclosure — the fix must not silence real blocked-state information on
/// any surface.
#[test]
fn next_step_parity_blocked_packet_all_surfaces_disclose() {
    let finding = incomplete_ts_finding();

    let output = check_output_for(finding);
    let config = RiprConfig::default();
    let no_suppressions: Vec<SuppressionEntry> = Vec::new();

    // Human surface
    // The human renderer wraps long Next step lines (#4323); compare on
    // collapsed whitespace so a wrap cannot hide or fake a phrase.
    let human = human_render_with_config(&output, &config)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    // #20589: the action line carries the disclosure, with its reason and the
    // commands that refuse, so the Next step no longer repeats it.
    for disclosure in [
        "Safe next action: this TypeScript preview finding's repair packet is not ready (",
        "`ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it",
    ] {
        assert_eq!(
            human.matches(disclosure).count(),
            1,
            "human surface must preserve blocked-case disclosure for incomplete packet.\nHuman output: {human}"
        );
    }
    assert!(
        !human.contains("no actionable repair packet is emitted"),
        "{human}"
    );

    // JSON surface
    let json_out = json_render_with_config(&output, &config, None);
    assert!(
        json_out.contains("no actionable repair packet is emitted"),
        "JSON surface must preserve blocked-case disclosure for incomplete packet.\nJSON output: {json_out}"
    );

    // SARIF surface
    let sarif_out = render_findings_sarif(&output, &config, &no_suppressions);
    let sarif_parse = serde_json::from_str::<serde_json::Value>(&sarif_out);
    assert!(
        sarif_parse.is_ok(),
        "SARIF output must be valid JSON; got: {sarif_out}"
    );
    let sarif_value = sarif_parse.unwrap_or(serde_json::Value::Null);
    let sarif_result = &sarif_value["runs"][0]["results"][0];
    let sarif_action = sarif_result["properties"]["suggested_next_action"]
        .as_str()
        .unwrap_or("");
    assert!(
        sarif_action.contains("no actionable repair packet is emitted"),
        "SARIF must preserve blocked-case disclosure for incomplete packet; got: {sarif_action}"
    );

    // SARIF message.text must ALSO preserve the blocked-state disclosure.
    let sarif_message = sarif_result["message"]["text"].as_str().unwrap_or("");
    assert!(
        sarif_message.contains("no actionable repair packet is emitted"),
        "SARIF message.text must preserve blocked-case disclosure for incomplete packet; got: {sarif_message}"
    );

    // GitHub surface (fix for #1209): blocked packet must still disclose on
    // the annotation so operators see the real state.
    let github_out = github_render_with_config(&output, &config);
    assert!(
        github_out.contains("no actionable repair packet is emitted"),
        "GitHub surface must preserve blocked-case disclosure for incomplete packet.\nGitHub output: {github_out}"
    );
}

/// #16708: the same complete evidence without the producer's declaration
/// witness, or with a witness for another call, is not a complete packet.
#[test]
fn reconcile_next_step_withholds_tail_without_repair_witness() {
    for witness in [
        None,
        Some("typescript_repair_witness: applyDiscount = applyDiscount(90, 100)"),
    ] {
        let mut finding = complete_ts_finding();
        finding
            .evidence
            .retain(|line| !line.starts_with("typescript_repair_witness: "));
        finding.evidence.extend(witness.map(str::to_string));
        let step = reconcile_next_step(&finding);
        assert!(
            !step.contains("the repair packet is complete (advisory"),
            "{witness:?}: {step}"
        );
        assert!(
            step.contains("no actionable repair packet is emitted"),
            "{witness:?}: {step}"
        );
    }
}

/// #20570: a related test whose expected value ripr could not read may already
/// cover the change, so the step sends the reader there before asking for an
/// assertion. Without that limitation line the producer's step is unchanged.
#[test]
fn unread_expected_value_step_checks_the_existing_test_first() {
    let mut finding = complete_ts_finding();
    let plain = {
        let mut plain = finding.clone();
        plain
            .evidence
            .retain(|line| !line.starts_with("typescript_verify_command:"));
        plain
    };
    assert_eq!(plain.class, ExposureClass::WeaklyExposed, "fixture subject");
    assert_eq!(
        Some(reconcile_next_step(&plain)),
        plain.recommended_next_step
    );

    finding.evidence = plain.evidence.clone();
    finding.evidence.push(
        "typescript_limitation_sample: typescript_dynamic_assertion_unresolved at tests/discount.test.ts:7"
            .to_string(),
    );
    let step = reconcile_next_step(&finding);
    assert!(
        step.starts_with("TypeScript preview advisory: check by hand whether the test at `tests/discount.test.ts:7` already covers this change; only if it does not, add or strengthen a focused assertion for the missing check `amount == threshold`; no actionable repair packet"),
        "{step}"
    );
}

/// #21856: machine surfaces must carry the typed refusal reason; human keeps the
/// separate `Not credited:` line and the referrer sentence in the next step.
const GUARDED_SKIP_REASON: &str = "the assertion is inside a block that an earlier `if std::env::var(\"SKIP_FEES\").is_ok() { return; }` can skip";
const NOT_CREDITED_REFERRER_STEP: &str = "ripr did not credit the `assert_eq!` in fees at src/lib.rs:10; the \"not credited\" note says why. That shape can keep the assertion from checking the change: move the check before the conditional return or onto a path that always runs.";

fn not_credited_refusal_finding() -> Finding {
    let mut finding = complete_ts_finding();
    finding.class = ExposureClass::ReachableUnrevealed;
    finding.ripr.reveal.observe = StageEvidence::new(
        StageState::No,
        Confidence::Medium,
        crate::domain::ASSERTION_CONTEXT_UNESTABLISHED,
    );
    finding.recommended_next_step = Some(NOT_CREDITED_REFERRER_STEP.to_string());
    finding.evidence = vec![format!(
        "{}{}",
        crate::domain::ASSERTION_NOT_CREDITED_PREFIX,
        format!("`assert_eq!` in fees at src/lib.rs:10: {GUARDED_SKIP_REASON}")
    )];
    finding
}

#[test]
fn self_contained_next_step_inlines_not_credited_reason() {
    let finding = not_credited_refusal_finding();
    let step = self_contained_next_step(&finding);
    assert!(step.contains("SKIP_FEES"), "{step}");
    assert!(step.contains(GUARDED_SKIP_REASON), "{step}");
    assert!(!step.contains("\"not credited\" note says why"), "{step}");
    let human = reconcile_next_step(&finding);
    assert!(human.contains("\"not credited\" note says why"), "{human}");
}

#[test]
fn self_contained_next_step_without_evidence_reason_drops_referrer() {
    let mut finding = not_credited_refusal_finding();
    finding.evidence.clear();
    let step = self_contained_next_step(&finding);
    assert!(!step.contains("\"not credited\" note says why"), "{step}");
    assert!(
        step.starts_with("ripr did not credit the `assert_eq!` in fees at src/lib.rs:10."),
        "{step}"
    );
}

#[test]
fn self_contained_next_step_leaves_unrelated_findings_unchanged() {
    let finding = complete_ts_finding();
    assert_eq!(
        self_contained_next_step(&finding),
        reconcile_next_step(&finding)
    );
}

#[test]
fn self_contained_next_step_keeps_colon_inside_refusal_reason() {
    const ALWAYS_FAILING_STEP: &str = "ripr did not credit the `assert_eq!` in t at tests/t.rs:3; the \"not credited\" note says why. Remove or fix the statement that fails on every run so the test can pass when the owner is right.";
    const REASON: &str = "the test holds `panic!(\"setup: missing fixture\")` before the assertion, so it fails on every run";
    let mut finding = not_credited_refusal_finding();
    finding.recommended_next_step = Some(ALWAYS_FAILING_STEP.to_string());
    finding.evidence = vec![format!(
        "{}{}",
        crate::domain::ASSERTION_NOT_CREDITED_PREFIX,
        format!("`assert_eq!` in t at tests/t.rs:3: {REASON}")
    )];
    let step = self_contained_next_step(&finding);
    assert!(step.contains("setup: missing fixture"), "{step}");
    assert!(step.contains("panic!"), "{step}");
    assert!(!step.contains("note says why"), "{step}");
    assert!(
        !step.contains(".."),
        "must not double the sentence-ending period: {step}"
    );
}

#[test]
fn self_contained_next_step_trims_trailing_period_before_inlining() {
    const REASON: &str = "the assertion is inside an ignored test.";
    let mut finding = not_credited_refusal_finding();
    finding.evidence = vec![format!(
        "{}{}",
        crate::domain::ASSERTION_NOT_CREDITED_PREFIX,
        format!("`assert_eq!` in fees at src/lib.rs:10: {REASON}")
    )];
    let step = self_contained_next_step(&finding);
    assert!(
        step.contains("; the assertion is inside an ignored test."),
        "{step}"
    );
    assert!(!step.contains("test.."), "{step}");
}
