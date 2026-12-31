#![cfg(not(ripr_lib_test_skip = "output"))]
//! Contract tests for `ripr check --format agent` (#11580).

use super::agent::{
    MAX_EXPLAIN_TESTS, MAX_GAP_LINES, MIN_GAP_LINES, gap_line_budget, render, render_finding,
};
use crate::app::{CheckDiffProvenance, CheckOutput, Mode};
use crate::config::RiprConfig;
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, DiscriminatorShape, DraftedBoundaryAssertion,
    ExposureClass, Finding, FlowSinkFact, FlowSinkKind, MissingDiscriminatorFact, OracleKind,
    OracleStrength, Probe, ProbeFamily, ProbeId, RelatedTest, RelatedTestMiss, RevealEvidence,
    RiprEvidence, SourceCurrentness, SourceLocation, StageEvidence, StageState, StaticLimitKind,
};
use std::path::PathBuf;

pub(super) fn finding(id: &str, class: ExposureClass, line: usize) -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: id.to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId(id.to_string()),
            location: SourceLocation::new("src/lib.rs", line, 1),
            owner: None,
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: None,
            expression: "pct >= 50".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        },
        class,
        ripr: RiprEvidence {
            reach: StageEvidence::new(StageState::Yes, Confidence::High, "reach"),
            infect: StageEvidence::new(StageState::Weak, Confidence::Medium, "infect"),
            propagate: StageEvidence::new(StageState::Yes, Confidence::High, "propagate"),
            reveal: RevealEvidence {
                observe: StageEvidence::new(StageState::Yes, Confidence::High, "observe"),
                discriminate: StageEvidence::new(
                    StageState::Weak,
                    Confidence::Medium,
                    "discriminate",
                ),
            },
        },
        confidence: 0.8,
        evidence: vec![],
        missing: vec![],
        flow_sinks: vec![],
        activation: ActivationEvidence::default(),
        stop_reasons: vec![],
        related_tests_matched_total: None,
        related_tests: vec![],
        recommended_next_step: None,
        language: None,
        language_status: None,
        owner_kind: None,
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: SourceCurrentness::CandidateCurrent,
        base_line: None,
        base_file: None,
    }
}

pub(super) fn weak_gap(id: &str, line: usize) -> Finding {
    let mut gap = finding(id, ExposureClass::WeaklyExposed, line);
    gap.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "pct == 50".to_string(),
        reason: "the boundary is never an input".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }];
    gap.related_tests = vec![RelatedTest {
        name: "discount_runs".to_string(),
        file: PathBuf::from("tests/t.rs"),
        line: 3,
        oracle: Some("assert!(discount(10, 100) > 0);".to_string()),
        oracle_kind: OracleKind::RelationalCheck,
        oracle_strength: OracleStrength::Weak,
        relation_reason: None,
        relation_confidence: None,
        miss: Some(RelatedTestMiss::WeakAssertion),
        role: Default::default(),
        miss_support: None,
    }];
    gap
}

/// Summary counts are derived from the supplied findings by the producer's
/// own summarizer, so the full-summary `verify=` counts agree with the
/// header on every fixture unless a test overrides them deliberately.
pub(super) fn output(findings: Vec<Finding>) -> CheckOutput {
    let summary = crate::analysis::summary::summarize_findings(1, &findings);
    CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: Some("origin/main".to_string()),
        summary,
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
        analysis_outcome: None,
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    }
}

pub(super) fn rendered(output: &CheckOutput) -> String {
    render(
        output,
        &RiprConfig::default(),
        None,
        CheckDiffProvenance::CommittedHistory,
    )
}

/// An `infection_unknown` whose unresolved edge is the named Rust helper
/// path, shaped after the mutated public-entry/private-helper fixtures.
fn trace_limited_infection_unknown(id: &str, line: usize) -> Finding {
    let mut limited = finding(id, ExposureClass::InfectionUnknown, line);
    limited.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    limited.recommended_next_step = Some("inspect the unresolved owner path".to_string());
    limited.evidence = vec![
        "limitation_first_unresolved_edge: entry `order_discount` -> owner `is_bulk` through a transitive Rust helper path".to_string(),
        "limitation_helper_boundary: private helper `is_bulk` behind public entry point `order_discount`; candidate path only".to_string(),
    ];
    limited
}

fn agent_dispatch(output: &CheckOutput, config: &RiprConfig) -> Result<String, String> {
    crate::output::render::render_check_with_config(
        output,
        &crate::app::OutputFormat::Agent,
        config,
    )
}

pub(super) fn outcome_output(
    kind: crate::analysis_outcome::AnalysisOutcomeKind,
    findings: Vec<Finding>,
) -> Result<CheckOutput, String> {
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
        AnalysisOutcomeCounts, AnalysisRecovery, AnalysisRecoveryKind, AnalysisStage,
    };
    let count = u64::try_from(findings.len()).map_err(|err| err.to_string())?;
    let mut output = output(findings);
    let limitations = if kind.is_complete() {
        Vec::new()
    } else {
        vec![AnalysisLimitation::new(
            AnalysisLimitationKind::ProducerFailure,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(AnalysisRecoveryKind::Retry, "retry the selected input")?,
        )]
    };
    output.analysis_outcome = Some(AnalysisOutcome::new(
        kind,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 1,
            candidate_line_count: 1,
            probe_count: count,
            finding_count: count,
        },
        limitations,
    )?);
    Ok(output)
}

#[test]
fn agent_dispatch_never_completes_incomplete_empty_or_exposed_reports() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind::{
        AnalysisFailed, PartialWithLimitations, UnsupportedInput,
    };
    for (kind, token) in [
        (PartialWithLimitations, "partial_with_limitations"),
        (UnsupportedInput, "unsupported_input"),
        (AnalysisFailed, "analysis_failed"),
    ] {
        for findings in [
            Vec::new(),
            vec![finding("probe:ok", ExposureClass::Exposed, 4)],
        ] {
            let output = outcome_output(kind, findings)?;
            let text = agent_dispatch(&output, &RiprConfig::default())?;
            assert!(
                text.contains(&format!("analysis=incomplete|outcome={token}\n")),
                "{text}"
            );
            assert!(text.contains("\nstop=analysis incomplete;"), "{text}");
            assert!(
                text.contains("|recovery=retry the selected input\n"),
                "{text}"
            );
            assert!(!text.contains("\ndone="), "{text}");
        }
    }
    Ok(())
}

/// #13658: an explicit empty/unparseable `--diff` yields a `no_scope`
/// outcome; stdout must not claim `done`. Control: a complete no-findings run
/// still says `done`.
#[test]
fn agent_no_scope_outcome_is_not_done_but_complete_no_findings_is() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind::{CompleteNoFindings, NoScope};
    let config = RiprConfig::default();
    let mut scoped = outcome_output(CompleteNoFindings, Vec::new())?;
    scoped.analysis_outcome = Some(crate::analysis_outcome::AnalysisOutcome::new(
        NoScope,
        crate::analysis_outcome::AnalysisIdentity::default(),
        crate::analysis_outcome::AnalysisOutcomeCounts::default(),
        Vec::new(),
    )?);
    let no_scope = agent_dispatch(&scoped, &config)?;
    assert!(
        no_scope.contains("\nstop=nothing was in scope"),
        "{no_scope}"
    );
    assert!(!no_scope.contains("done="), "{no_scope}");
    let clean = agent_dispatch(&outcome_output(CompleteNoFindings, Vec::new())?, &config)?;
    assert!(
        clean.contains("\ndone=no changed behavior found"),
        "{clean}"
    );
    Ok(())
}

#[test]
fn agent_dispatch_keeps_partial_gaps_and_complete_controls() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind::{
        CompleteNoFindings, CompleteWithFindings, PartialWithLimitations,
    };
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let config = RiprConfig::default();
    let partial = outcome_output(PartialWithLimitations, vec![weak_gap("probe:gap", 2)])?;
    let text = agent_dispatch(&partial, &config)?;
    assert!(
        text.contains("analysis=incomplete|outcome=partial_with_limitations\n"),
        "{text}"
    );
    assert!(text.contains("|id=probe:gap\n"), "{text}");
    assert!(
        text.contains("next=ripr explain --format agent probe:gap\n"),
        "{text}"
    );
    assert!(
        !text.contains("\ndone=") && !text.contains("\nstop="),
        "{text}"
    );

    for (kind, findings) in [
        (CompleteNoFindings, Vec::new()),
        (
            CompleteWithFindings,
            vec![finding("probe:ok", ExposureClass::Exposed, 4)],
        ),
    ] {
        let text = agent_dispatch(&outcome_output(kind, findings)?, &config)?;
        assert!(text.contains("\ndone="), "{text}");
        assert!(
            !text.contains("analysis=incomplete") && !text.contains("\nstop="),
            "{text}"
        );
    }
    let text = agent_dispatch(
        &outcome_output(CompleteWithFindings, vec![weak_gap("probe:gap", 2)])?,
        &config,
    )?;
    assert!(
        text.contains("next=ripr explain --format agent probe:gap\n"),
        "{text}"
    );
    assert!(
        !text.contains("analysis=incomplete") && !text.contains("\ndone="),
        "{text}"
    );
    // A producer-declared advisory limitation does not make a complete run
    // incomplete. Testing limitations.len() instead of the closed kind is wrong.
    let advisory_limit = AnalysisLimitation::new(
        AnalysisLimitationKind::EolOnlyChurn,
        AnalysisStage::DiffParse,
        AnalysisRecovery::new(AnalysisRecoveryKind::Retry, "review the line-ending change")?,
    );
    let mut advisory = outcome_output(CompleteNoFindings, Vec::new())?;
    advisory
        .analysis_outcome
        .as_mut()
        .ok_or("missing complete control outcome")?
        .limitations
        .push(advisory_limit.clone());
    let text = agent_dispatch(&advisory, &config)?;
    assert!(text.contains("\ndone="), "{text}");
    assert!(!text.contains("analysis=incomplete"), "{text}");
    // An advisory row before the limiting cause must not displace the actual
    // failure's recovery. The omission count includes all undisplayed rows.
    let mut mixed = outcome_output(PartialWithLimitations, Vec::new())?;
    mixed
        .analysis_outcome
        .as_mut()
        .ok_or("missing partial control outcome")?
        .limitations
        .insert(0, advisory_limit);
    let text = agent_dispatch(&mixed, &config)?;
    assert!(text.contains("limitation=producer_failure|"), "{text}");
    assert!(
        text.contains("|recovery=retry the selected input\n"),
        "{text}"
    );
    assert!(text.contains("+1 more analysis limitations;"), "{text}");
    assert!(!text.contains("limitation=eol_only_churn|"), "{text}");
    Ok(())
}

/// #13894: the requested-scope note is its own `scope_note=` line, appears
/// once, and is not counted as an additional analysis limitation.
#[test]
fn agent_scope_note_line_is_single_and_not_counted_as_a_limitation() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind::{
        CompleteNoFindings, PartialWithLimitations,
    };
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let note = || -> Result<AnalysisLimitation, String> {
        AnalysisLimitation::new(
            AnalysisLimitationKind::RequestedScopeExcluded,
            AnalysisStage::DiffLoad,
            AnalysisRecovery::new(AnalysisRecoveryKind::Retry, "rerun without --exclude")?,
        )
        .with_affected_items(2)
    };
    let config = RiprConfig::default();

    let mut complete = outcome_output(CompleteNoFindings, Vec::new())?;
    complete
        .analysis_outcome
        .as_mut()
        .ok_or("missing complete outcome")?
        .limitations
        .push(note()?);
    let text = agent_dispatch(&complete, &config)?;
    assert_eq!(text.matches("scope_note=").count(), 1, "{text}");
    assert!(text.contains("scope_note=2 file(s) left out"), "{text}");
    assert!(!text.contains("analysis=incomplete"), "{text}");

    // Partial run with a real limitation plus the note: the note is neither
    // the displayed limitation nor part of the "+N more" count.
    let mut partial = outcome_output(PartialWithLimitations, Vec::new())?;
    partial
        .analysis_outcome
        .as_mut()
        .ok_or("missing partial outcome")?
        .limitations
        .push(note()?);
    let text = agent_dispatch(&partial, &config)?;
    assert_eq!(text.matches("scope_note=").count(), 1, "{text}");
    assert!(text.contains("limitation=producer_failure|"), "{text}");
    assert!(!text.contains("more analysis limitations"), "{text}");

    // Negative: a partial run without a note carries no scope_note line.
    let plain = outcome_output(PartialWithLimitations, Vec::new())?;
    let text = agent_dispatch(&plain, &config)?;
    assert!(!text.contains("scope_note="), "{text}");
    Ok(())
}

#[test]
fn top_gap_carries_location_missing_value_test_id_and_next_command() {
    let text = rendered(&output(vec![
        weak_gap("probe:a", 2),
        finding("probe:ok", ExposureClass::Exposed, 9),
    ]));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0],
        "#ripr agent static-advisory base=origin/main findings=2 gaps=1 exposed=1 weakly_exposed=1"
    );
    assert_eq!(
        lines[1],
        "weakly_exposed|src/lib.rs:2|pct >= 50|missing=pct == 50|test=t1|id=probe:a"
    );
    // RIPR-SPEC-0429: the staged-evidence states follow the record directly.
    assert_eq!(
        lines[2],
        "stages=reach:yes,infect:weak,propagate:yes,observe:yes,discriminate:weak"
    );
    assert_eq!(
        lines[3],
        "t1=tests/t.rs:3 discount_runs relational_check `assert!(discount(10, 100) > 0);` miss=weak_assertion"
    );
    assert_eq!(lines[4], "next=ripr explain --format agent probe:a");
    // #13516: the verification record is last and repeats the header's full
    // counts (2 findings, 1 exposed); no outcome means refused.
    assert_eq!(
        lines[5],
        "verify=refused|outcome=missing|findings=2|exposed=1|reason=outcome_missing,unexposed_findings_remain"
    );
    assert_eq!(lines.len(), 6, "{text}");
}

/// A gap with several missing facts shows the first and counts the rest, so
/// the agent loop's "one code value" DETAIL skip never hides a second fact.
#[test]
fn gap_row_counts_missing_facts_beyond_the_first() {
    let mut gap = weak_gap("probe:a", 2);
    let second = MissingDiscriminatorFact {
        value: "pct == 49".to_string(),
        ..gap.activation.missing_discriminators[0].clone()
    };
    gap.activation.missing_discriminators.push(second);
    let text = rendered(&output(vec![gap]));
    assert!(
        text.lines()
            .any(|line| line
                == "weakly_exposed|src/lib.rs:2|pct >= 50|missing=pct == 50 (+1 more)|test=t1|id=probe:a"),
        "{text}"
    );
    // A second reason for the same value is not a second fact.
    let mut repeated = weak_gap("probe:a", 2);
    let same_value = MissingDiscriminatorFact {
        reason: "another reason".to_string(),
        ..repeated.activation.missing_discriminators[0].clone()
    };
    repeated.activation.missing_discriminators.push(same_value);
    let repeated = rendered(&output(vec![repeated]));
    assert!(repeated.contains("|missing=pct == 50|"), "{repeated}");
    let single = rendered(&output(vec![weak_gap("probe:a", 2)]));
    assert!(single.contains("|missing=pct == 50|"), "{single}");
    assert!(!single.contains("more)"), "{single}");
}

/// RIPR-SPEC-0429: a record-free terminal run (done=) prints no `stages=`
/// line; a `stages=` token is only emitted for records the run lists.
#[test]
fn record_free_terminal_runs_print_no_stages_line() {
    let done = rendered(&output(vec![finding(
        "probe:ok",
        ExposureClass::Exposed,
        4,
    )]));
    assert!(done.contains("\ndone="), "{done}");
    assert!(!done.contains("stages="), "{done}");
}

/// #13157: all three compact check drill-ins retain the same source
/// identity and opt into compact explain. Policy-bearing reports keep the
/// old route, including artifact replay, which rejects the agent format.
#[test]
fn agent_explain_navigation_preserves_scope_format_and_policy_compatibility() -> Result<(), String>
{
    use crate::analysis::DiffScopeFilter;
    use crate::app::{CheckInput, FindingDrillIn, finding_navigation_with_worktree};
    use crate::output::suppressions::CheckSuppressionOutcome;
    use std::path::Path;

    let selector = "probe:src/owner's file.rs:predicate:abc";
    let mut input = CheckInput {
        root: PathBuf::from("repo with 'quote'"),
        base: Some("topic/base".to_string()),
        mode: Mode::Ready,
        include_unchanged_tests: false,
        perl_facts_path: Some(PathBuf::from("facts with space.json")),
        scope: DiffScopeFilter::new(
            ["src/owner's file.rs".to_string()],
            ["generated/**".to_string()],
        )
        .map_err(|error| format!("valid navigation scope expected: {error:?}"))?,
        ..CheckInput::default()
    };
    for policy_present in [false, true] {
        input.suppression_policy = policy_present.then(|| PathBuf::from("policy with space.toml"));
        for (case, worktree, diff, artifact) in [
            ("committed", false, None, None),
            ("worktree", true, None, None),
            (
                "diff",
                false,
                Some(Path::new("change with 'quote'.diff")),
                None,
            ),
            (
                "artifact",
                false,
                None,
                Some(Path::new("saved with 'quote'.json")),
            ),
        ] {
            input.diff_file = diff.map(Path::to_path_buf);
            let navigation = finding_navigation_with_worktree(&input, artifact, true, worktree);
            let ordinary = navigation.explain_command(selector);
            assert!(!ordinary.contains("--format"), "{ordinary}");
            let expected = if policy_present {
                format!("next={ordinary}")
            } else {
                format!("next={}", navigation.explain_command_compact(selector))
            };
            let drill_in = FindingDrillIn::Commands(navigation);
            for target in [
                weak_gap(selector, 2),
                reach_limited_weak(selector, 2),
                finding(selector, ExposureClass::NoStaticPath, 2),
            ] {
                let reach_limited = target.static_limit_kind.is_some();
                let stopped = target.class == ExposureClass::NoStaticPath;
                let mut report = output(vec![target]);
                report.root = input.root.clone();
                report.base = input.base.clone();
                // Empty matches are intentional: an explicit policy still
                // has the replay constraint when it suppresses no finding.
                report.suppression = policy_present.then(|| CheckSuppressionOutcome {
                    policy_path: "policy with space.toml".to_string(),
                    suppressed: Vec::new(),
                    warnings: Vec::new(),
                });
                let text = render(
                    &report,
                    &RiprConfig::default(),
                    Some(&drill_in),
                    CheckDiffProvenance::from_effective_source(worktree, diff.is_some()),
                );
                let next: Vec<&str> = text
                    .lines()
                    .filter(|line| line.starts_with("next="))
                    .collect();
                assert_eq!(
                    next,
                    [expected.as_str()],
                    "{case}, policy={policy_present}: {text}"
                );
                assert!(!text.contains("done="), "{case}: {text}");
                assert_eq!(text.contains("\nstop="), stopped, "{case}: {text}");
                assert_eq!(
                    text.contains("\nopen=a static limit leaves reach unconfirmed"),
                    reach_limited,
                    "{case}, policy={policy_present}: {text}"
                );
                assert_eq!(
                    text.matches("--format agent").count(),
                    usize::from(!policy_present),
                    "{case}, policy={policy_present}: {text}"
                );
            }
        }
    }
    Ok(())
}

/// #13157: the agent surface's drill-in carries exactly one `--format agent`,
/// inserted before the (possibly quoted) selector, while the human
/// navigation keeps the flag-free command. The legacy navigation pins the
/// insertion point; scoped drill-ins are pinned end-to-end in cli_smoke.
#[test]
fn agent_drill_in_carries_the_compact_format_before_the_selector() {
    let navigation = crate::app::FindingNavigation::legacy();
    assert_eq!(
        navigation.explain_command_compact("probe:a"),
        "ripr explain --format agent probe:a"
    );
    // Quoting is host-dependent (single quotes off-Windows, double quotes on
    // Windows consoles), so derive the expected rendering from the same
    // `shell_arg` helper the production call site uses.
    let spaced = "probe:my gap";
    assert_eq!(
        navigation.explain_command_compact(spaced),
        format!(
            "ripr explain --format agent {}",
            crate::agent::loop_commands::shell_arg(spaced)
        )
    );
    // Human navigation is unchanged (negative control).
    assert_eq!(
        navigation.explain_command("probe:a"),
        "ripr explain probe:a"
    );
}

#[test]
fn exposed_only_run_is_done_with_no_gap_lines_or_next() {
    let text = rendered(&output(vec![finding(
        "probe:ok",
        ExposureClass::Exposed,
        4,
    )]));
    assert!(text.starts_with("#ripr agent static-advisory"), "{text}");
    assert!(
        text.contains("\ndone=no weak or unobserved gap left"),
        "{text}"
    );
    assert!(!text.contains("|src/lib.rs"), "{text}");
    assert!(!text.contains("next="), "{text}");
    assert!(!text.contains("limits="), "{text}");
}

#[test]
fn exposed_only_run_with_unanalyzed_files_stops_instead_of_done() {
    let mut blocked = output(vec![finding("probe:ok", ExposureClass::Exposed, 4)]);
    blocked.unanalyzed_working_tree = true;
    let text = rendered(&blocked);
    assert!(text.contains("\nunanalyzed=uncommitted_edits|"), "{text}");
    assert!(text.contains("\nstop=changes were not analyzed"), "{text}");
    assert!(!text.contains("done="), "{text}");

    let mut ignored = output(vec![finding("probe:ok", ExposureClass::Exposed, 4)]);
    ignored.ignored_working_tree_source_paths = vec!["gen/a.rs".to_string()];
    let text = rendered(&ignored);
    assert!(text.contains("\nunanalyzed=gitignored|"), "{text}");
    assert!(
        text.contains("\ndone=no weak or unobserved gap left"),
        "{text}"
    );
}

/// The audit repro: for an `infection_unknown` whose missing link is a
/// named Rust helper path, every surface carries the human surface's
/// limitation-specific action instead of generic co-located-test advice.
#[test]
fn trace_limited_infection_unknown_surfaces_share_the_limitation_action() {
    let limited = trace_limited_infection_unknown("probe:trace", 2);
    let action = crate::output::next_step::reconcile_next_step(&limited);
    assert!(
        action.starts_with(
            "Tests through the public API cannot close this static-analysis limitation:"
        ),
        "{action}"
    );
    let check_output = output(vec![limited.clone()]);
    let flowed = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    // Human prose omits the field-final period; the action itself is the
    // same sentence either way.
    let action_key = action.trim_end_matches('.');

    let human = super::render_with_config(&check_output, &RiprConfig::default());
    assert!(flowed(&human).contains(action_key), "{human}");
    let human_full = super::render_full_with_config(&check_output, &RiprConfig::default());
    assert!(flowed(&human_full).contains(action_key), "{human_full}");
    let human_explain = super::render_finding_with_context_command(
        &limited,
        &RiprConfig::default(),
        "ripr context probe:trace",
        std::path::Path::new("repo"),
    );
    assert!(
        flowed(&human_explain).contains(action_key),
        "{human_explain}"
    );

    let agent_check = rendered(&check_output);
    assert!(agent_check.contains(action_key), "{agent_check}");
    assert!(
        !agent_check.contains("the documented route is a co-located test"),
        "{agent_check}"
    );
    let agent_explain = explained(&limited);
    assert!(agent_explain.contains(action_key), "{agent_explain}");
    assert!(
        !agent_explain.contains("the documented route is a co-located test"),
        "{agent_explain}"
    );

    // Negative control: the generic no-static-path fallback keeps the
    // co-located route when no named unresolved edge exists.
    let generic = rendered(&output(vec![finding(
        "probe:generic",
        ExposureClass::NoStaticPath,
        7,
    )]));
    assert!(generic.contains("co-located test"), "{generic}");
}

#[test]
fn static_limited_run_stops_and_names_the_limit_instead_of_a_gap() {
    let text = rendered(&output(vec![finding(
        "probe:np",
        ExposureClass::NoStaticPath,
        7,
    )]));
    assert!(
        text.contains("\nstop=ripr cannot tell from reading the code"),
        "{text}"
    );
    // #13238: the terminal names the documented co-located-test route; it
    // must not claim nothing more is fixable while the human surface
    // recommends adding a test for the same finding.
    assert!(
        !text.contains("nothing more is fixable from the test side"),
        "{text}"
    );
    assert!(text.contains("co-located test"), "{text}");
    assert!(text.contains("\nlimits=no_static_path:1\n"), "{text}");
    assert!(text.contains(" gaps=0 "), "{text}");
    // The all-limited run still carries a bounded route to the evidence: the
    // ripr explain drill-in.
    // The finding is named on a row so an agent learns it exists, but the
    // row carries neither `missing=` (nothing concrete to assert) nor
    // `limit=` (the producer named no limit kind).
    assert!(
        text.contains("no_static_path|src/lib.rs:7|") && text.contains("|test=-|id=probe:np"),
        "{text}"
    );
    assert!(!text.contains("missing="), "{text}");
    assert!(
        text.lines()
            .any(|line| line == "next=ripr explain --format agent probe:np"),
        "{text}"
    );
}

/// #11825: triage can select a static-limited finding (higher repair rank)
/// while an omitted weakly_exposed finding is still a test-side gap. The
/// stop projection must follow the remaining gap, not the selected limit.
#[test]
fn open_test_side_gap_suppresses_stop_when_selected_finding_is_limited() {
    let mut limited = finding("probe:limited", ExposureClass::StaticUnknown, 1);
    limited.recommended_next_step = Some("inspect the unresolved owner".to_string());
    let text = rendered(&output(vec![limited, weak_gap("probe:gap", 2)]));
    assert!(!text.contains("\nstop="), "{text}");
    assert!(text.contains(" gaps=1 "), "{text}");
    assert!(
        text.contains(
            "weakly_exposed|src/lib.rs:2|pct >= 50|missing=pct == 50|test=t1|id=probe:gap"
        ),
        "{text}"
    );
    assert!(
        text.lines()
            .any(|line| line == "next=ripr explain --format agent probe:gap"),
        "{text}"
    );
    assert!(text.contains("\nlimits=static_unknown:1\n"), "{text}");
}

/// #11825 negative: a weakly_exposed finding that is itself static-limited
/// is not an open test-side gap, so `stop=` stays, unless it also carries a
/// `weak_assertion` row (see `reach_limit_with_weak_assertion_row_does_not_stop`).
/// #13238: the run still owes the bounded route — the record and the
/// `ripr explain` drill-in appear above the terminal line.
#[test]
fn static_limited_weakly_exposed_alone_keeps_stop() {
    let mut limited_weak = weak_gap("probe:limited-weak", 4);
    limited_weak.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    limited_weak.related_tests[0].oracle_strength = OracleStrength::Strong;
    let text = rendered(&output(vec![limited_weak]));
    assert!(text.contains("\nstop="), "{text}");
    assert!(text.contains(" gaps=0 "), "{text}");
    // The row names the producer's limit kind instead of `missing=`.
    assert!(
        text.contains("|limit=rust_transitive_reach_unresolved|")
            && text.contains("|id=probe:limited-weak"),
        "{text}"
    );
    assert!(!text.contains("missing="), "{text}");
    assert!(
        text.lines()
            .any(|line| line == "next=ripr explain --format agent probe:limited-weak"),
        "{text}"
    );
}

/// A weakly exposed finding behind the reach-only limit, shaped like the
/// humantime fortnight commit: the one related test asserts only `is_ok()`.
fn reach_limited_weak(id: &str, line: usize) -> Finding {
    let mut limited = weak_gap(id, line);
    limited.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    limited.related_tests[0].relation_reason = Some(crate::domain::RelationReason::DirectOwnerCall);
    limited
}

/// #11825: every finding is static-limited, so `gaps=0`, but a reach-only
/// limit does not make a smoke-only related test fixable-from-nowhere. The
/// report must not print `stop=`; it prints `open=` and the drill-in.
#[test]
fn reach_limit_with_weak_assertion_row_does_not_stop() {
    let text = rendered(&output(vec![
        reach_limited_weak("probe:fortnight", 264),
        finding("probe:enum", ExposureClass::StaticUnknown, 316),
    ]));
    assert!(!text.contains("stop="), "{text}");
    // #13803: the listed open row is counted beside `gaps=0`.
    assert!(text.contains(" gaps=0 unconfirmed_gaps=1 "), "{text}");
    assert!(
        text.contains("\nopen=a static limit leaves reach unconfirmed"),
        "{text}"
    );
    assert!(
        text.contains(
            "weakly_exposed|src/lib.rs:264|pct >= 50|missing=-|test=t1|id=probe:fortnight"
        ),
        "{text}"
    );
    assert!(text.contains("miss=weak_assertion"), "{text}");
    assert!(
        text.contains("\nlimits=static_unknown:1,weakly_exposed:1\n"),
        "{text}"
    );
    assert!(
        text.lines()
            .any(|line| line == "next=ripr explain --format agent probe:fortnight"),
        "{text}"
    );
}

/// #14483: the `open=` row names the first bound weak row of the best shared
/// observation tier, so a listed-first assertion on a different value
/// gives way to the row that can observe the change. With equal observation
/// tiers, the listed-first row is named again.
#[test]
fn the_open_row_names_a_weak_row_that_can_observe_the_change() {
    let mut open = reach_limited_weak("probe:fortnight", 264);
    open.related_tests[0].name = "reaches_the_change".to_string();
    open.related_tests[0].line = 9;
    let mut other_value = open.related_tests[0].clone();
    other_value.name = "listed_first".to_string();
    other_value.line = 3;
    other_value.relation_reason = Some(crate::domain::RelationReason::HelperOwnerCall);
    other_value.miss = Some(RelatedTestMiss::AssertionNotObserving);
    open.related_tests.insert(0, other_value);
    let text = rendered(&output(vec![open.clone()]));
    assert!(text.contains("\nopen="), "{text}");
    assert!(
        text.contains("\nt1=tests/t.rs:9 reaches_the_change "),
        "{text}"
    );
    open.related_tests[0].miss = Some(RelatedTestMiss::WeakAssertion);
    let text = rendered(&output(vec![open]));
    assert!(text.contains("\nt1=tests/t.rs:3 listed_first "), "{text}");
}

/// #11825: more open findings than `MAX_GAP_LINES` print the cap and an
/// exact omitted count; `reachable_unrevealed` opens the same way.
#[test]
fn open_limited_findings_over_the_cap_report_the_omitted_count() {
    let total = MIN_GAP_LINES + 2;
    let mut findings = Vec::new();
    for index in 0..total {
        let mut open = reach_limited_weak(&format!("probe:open{index}"), 10 + index);
        if index == 0 {
            open.class = ExposureClass::ReachableUnrevealed;
        }
        findings.push(open);
    }
    let text = rendered(&output(findings));
    assert!(text.contains("\nopen="), "{text}");
    assert!(!text.contains("stop="), "{text}");
    assert!(
        text.matches("|test=t1|id=probe:open").count() <= MIN_GAP_LINES,
        "{text}"
    );
    assert!(
        text.contains("\n+2 more open findings not shown: src/lib.rs:15-16\n"),
        "{text}"
    );
}

/// #11825 negative: the same reach limit with no weak-assertion row (the
/// fixed-tree shape: exact-value tests remain, only the limit is left) still
/// stops, and so does a weak row behind a different limit kind. #13238: the
/// stop is no longer a dead end — bounded records and the drill-in appear.
#[test]
fn reach_limit_without_weak_assertion_row_keeps_stop() {
    let mut fixed = reach_limited_weak("probe:fixed", 264);
    fixed.related_tests[0].miss = Some(RelatedTestMiss::ObservationUnconfirmed);
    fixed.related_tests[0].oracle_strength = OracleStrength::Strong;
    let text = rendered(&output(vec![fixed]));
    assert!(text.contains("\nstop="), "{text}");
    assert!(!text.contains("open="), "{text}");
    assert!(!text.contains("unconfirmed_gaps="), "{text}");
    assert!(
        text.contains("|limit=rust_transitive_reach_unresolved|"),
        "{text}"
    );
    assert!(text.contains("|id=probe:fixed"), "{text}");
    assert!(
        text.lines()
            .any(|line| line == "next=ripr explain --format agent probe:fixed"),
        "{text}"
    );

    let mut other_kind = weak_gap("probe:macro", 5);
    other_kind.static_limit_kind = Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved);
    let text = rendered(&output(vec![other_kind]));
    assert!(text.contains("\nstop="), "{text}");
    assert!(!text.contains("open="), "{text}");
    assert!(
        text.contains("|limit=rust_macro_wrapped_assertion_unresolved|"),
        "{text}"
    );
    assert!(text.contains("|id=probe:macro"), "{text}");
    assert!(
        text.lines()
            .any(|line| line == "next=ripr explain --format agent probe:macro"),
        "{text}"
    );
}

/// #13238: an all-limited run with more findings than the record floor caps
/// the records and counts the rest explicitly, the same bounded shape the
/// `open=` path uses.
#[test]
fn all_limited_records_cap_over_the_floor_and_count_the_rest() {
    let total = MIN_GAP_LINES + 2;
    let findings: Vec<Finding> = (0..total)
        .map(|index| {
            finding(
                &format!("probe:lim{index}"),
                ExposureClass::NoStaticPath,
                10 + index,
            )
        })
        .collect();
    let text = rendered(&output(findings));
    assert!(text.contains("\nstop="), "{text}");
    assert!(text.contains(" gaps=0 "), "{text}");
    // None carries a concrete discriminator; each still gets a `limit=` row,
    // capped at the floor with the rest counted.
    assert_eq!(
        text.matches("no_static_path|src/lib.rs:").count(),
        MIN_GAP_LINES,
        "{text}"
    );
    assert!(
        text.contains("\n+2 more limited findings not shown: src/lib.rs:15-16\n"),
        "{text}"
    );
    assert!(text.contains("\nlimits=no_static_path:7\n"), "{text}");
    assert!(
        text.lines()
            .any(|line| line == "next=ripr explain --format agent probe:lim0"),
        "{text}"
    );
}

/// Findings on one owner print one `owner=` line; a new owner prints its own.
#[test]
fn limited_rows_print_owner_only_when_it_changes() {
    let mut findings = Vec::new();
    for (id, line, owner) in [
        ("probe:o1", 1, "src/lib.rs::levy"),
        ("probe:o2", 2, "src/lib.rs::levy"),
        ("probe:o3", 3, "src/lib.rs::fee"),
    ] {
        let mut f = finding(id, ExposureClass::NoStaticPath, line);
        f.probe.owner = Some(crate::domain::SymbolId(owner.to_string()));
        findings.push(f);
    }
    let text = rendered(&output(findings));
    assert_eq!(text.matches("\nowner=levy\n").count(), 1, "{text}");
    assert_eq!(text.matches("\nowner=fee\n").count(), 1, "{text}");
    assert_eq!(text.matches("|limit=").count(), 0, "{text}");
}

/// #19717: a gap row whose `missing=` names the check still names its owner,
/// once per run of rows on one owner, so an agent reading only the find
/// output knows which function to test without a `ripr explain` call.
#[test]
fn gap_rows_name_their_owner_once_per_owner() {
    let mut findings = Vec::new();
    for (id, line, owner) in [
        ("probe:g1", 1, "src/lib.rs::levy"),
        ("probe:g2", 2, "src/lib.rs::levy"),
        ("probe:g3", 3, "src/lib.rs::fee"),
    ] {
        let mut gap = weak_gap(id, line);
        gap.probe.owner = Some(crate::domain::SymbolId(owner.to_string()));
        findings.push(gap);
    }
    let text = rendered(&output(findings));
    assert!(text.contains("|missing=pct == 50|"), "{text}");
    let lines: Vec<&str> = text.lines().collect();
    let owners: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with("owner="))
        .collect();
    assert_eq!(owners, ["owner=levy", "owner=fee"], "{text}");
    // Each owner line follows the `stages=` row of its first record.
    let levy = lines.iter().position(|line| *line == "owner=levy");
    let first_row = lines
        .iter()
        .position(|line| line.contains("|src/lib.rs:1|"));
    assert_eq!(levy, first_row.map(|row| row + 2), "{text}");
    assert!(
        lines
            .get(levy.map_or(0, |at| at - 1))
            .is_some_and(|line| line.starts_with("stages=")),
        "{text}"
    );
}

/// The dedupe compares the full owner id and only the directly preceding row:
/// a same-named function in another file, or the same owner after a row
/// with no owner, prints its own line.
#[test]
fn owner_dedupe_keys_on_the_full_owner_and_the_preceding_row() {
    let mut findings = Vec::new();
    for (id, line, owner) in [
        ("probe:g1", 1, Some("src/lib.rs::run")),
        ("probe:g2", 2, Some("src/other.rs::run")),
        ("probe:g3", 3, None),
        ("probe:g4", 4, Some("src/other.rs::run")),
    ] {
        let mut gap = weak_gap(id, line);
        gap.probe.owner = owner.map(|owner| crate::domain::SymbolId(owner.to_string()));
        findings.push(gap);
    }
    let text = rendered(&output(findings));
    assert_eq!(text.matches("\nowner=run\n").count(), 3, "{text}");
}

/// A gap without a recorded owner prints no `owner=` line.
#[test]
fn a_gap_row_without_an_owner_prints_no_owner_line() {
    let text = rendered(&output(vec![weak_gap("probe:g1", 1)]));
    assert!(text.contains("|missing=pct == 50|"), "{text}");
    assert!(!text.contains("owner="), "{text}");
}

/// #13238 measured repro: two no_static_path findings and no gaps. The agent
/// surface must not collapse to a bare stop line while the human surface for
/// the same run names a file, a gap id, and the co-located-test next step.
#[test]
fn all_no_static_path_run_matches_the_human_surface_route() {
    let text = rendered(&output(vec![
        finding(
            "gap:rust:src/lib.rs:levy:predicate_boundary:predicate:vip",
            ExposureClass::NoStaticPath,
            15,
        ),
        finding(
            "gap:rust:src/lib.rs:fee:predicate_boundary:predicate:std",
            ExposureClass::NoStaticPath,
            40,
        ),
    ]));
    assert!(text.contains(" gaps=0 "), "{text}");
    assert!(text.contains("no_static_path=2"), "{text}");
    assert!(!text.contains("nothing more is fixable"), "{text}");
    assert!(text.contains("co-located test"), "{text}");
    assert!(!text.contains("missing=-"), "{text}");
    assert!(
        text.contains(
            "next=ripr explain --format agent gap:rust:src/lib.rs:levy:predicate_boundary:predicate:vip\n"
        ),
        "{text}"
    );
}

/// #12058: a weak row must be bound to the changed owner to open the finding.
/// Without that binding, keep the limit and its drill-in.
#[test]
fn reach_limit_with_an_unbound_weak_row_keeps_stop() {
    use crate::domain::RelationReason;
    for reason in [
        None,
        Some(RelationReason::SameTestFile),
        Some(RelationReason::SameModule),
        Some(RelationReason::WeakTokenSubstring),
        Some(RelationReason::OwnerNamedTest),
        Some(RelationReason::SeamCalleeCall),
    ] {
        let mut limited = reach_limited_weak("probe:unrelated", 264);
        limited.related_tests[0].file = PathBuf::from("src/lib.rs");
        limited.related_tests[0].relation_reason = reason;
        let text = rendered(&output(vec![limited]));
        assert!(text.contains("\nstop="), "{reason:?}: {text}");
        assert!(!text.contains("open="), "{reason:?}: {text}");
        assert!(text.contains("|id=probe:unrelated"), "{reason:?}: {text}");
        assert!(
            text.lines()
                .any(|line| line == "next=ripr explain --format agent probe:unrelated"),
            "{reason:?}: {text}"
        );
    }
    for reason in [
        RelationReason::DirectOwnerCall,
        RelationReason::HelperOwnerCall,
    ] {
        let mut limited = reach_limited_weak("probe:bound", 264);
        limited.related_tests[0].relation_reason = Some(reason);
        let text = rendered(&output(vec![limited]));
        assert!(text.contains("\nopen="), "{reason:?}: {text}");
        assert!(!text.contains("stop="), "{reason:?}: {text}");
    }
}

/// #12058: a proximity-only weak row ahead of an owner-bound weak row must not
/// hide the bound one; the bound row opens the finding and is the one shown.
#[test]
fn reach_limit_prefers_a_later_owner_bound_row_over_a_proximity_only_one() {
    use crate::domain::RelationReason;
    let mut limited = reach_limited_weak("probe:mixed", 264);
    let mut proximity = limited.related_tests[0].clone();
    proximity.name = "unrelated_same_file".to_string();
    proximity.relation_reason = Some(RelationReason::SameTestFile);
    limited.related_tests[0].relation_reason = Some(RelationReason::DirectOwnerCall);
    // The proximity row comes first.
    limited.related_tests.insert(0, proximity);
    let text = rendered(&output(vec![limited]));
    assert!(text.contains("\nopen="), "{text}");
    assert!(!text.contains("stop="), "{text}");
    assert!(text.contains("discount_runs"), "{text}");
    assert!(!text.contains("unrelated_same_file"), "{text}");
}

/// #11825 negative: a non-current (base-side) limited weak finding is not
/// open work.
#[test]
fn base_side_reach_limited_weak_row_keeps_stop() {
    let mut old = reach_limited_weak("probe:old", 3);
    old.source_currentness = SourceCurrentness::BaseDeleted;
    let text = rendered(&output(vec![old]));
    assert!(!text.contains("open="), "{text}");
    assert!(text.contains("\nstop="), "{text}");
}

#[test]
fn empty_scope_and_no_scope_are_distinct_terminal_states() {
    let clean = rendered(&output(Vec::new()));
    assert!(
        clean.contains("\ndone=no changed behavior found in scope"),
        "{clean}"
    );
    let mut unscoped = output(Vec::new());
    unscoped.no_scope_provided = true;
    let stopped = rendered(&unscoped);
    assert!(
        stopped.contains("\nstop=nothing was analyzed (no scope)"),
        "{stopped}"
    );
    assert!(!stopped.contains("done="), "{stopped}");
}

/// #13658: a no-scope or no-analyzable-source diff examined nothing, so the
/// agent format stops with a refused `verify=` instead of `done=`; a diff that
/// changed analyzable Rust source and found nothing keeps `done=`.
#[test]
fn nothing_analyzed_stops_and_refuses_verify_while_a_valid_diff_stays_done() -> Result<(), String> {
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisOutcome, AnalysisOutcomeCounts, AnalysisOutcomeKind,
    };
    let outcome = |kind, changed_file_count| {
        AnalysisOutcome::new(
            kind,
            AnalysisIdentity::default(),
            AnalysisOutcomeCounts {
                changed_file_count,
                changed_line_count: changed_file_count,
                ..AnalysisOutcomeCounts::default()
            },
            Vec::new(),
        )
    };
    let mut empty = output(Vec::new());
    empty.analysis_outcome = Some(outcome(AnalysisOutcomeKind::NoScope, 0)?);
    let stopped = rendered(&empty);
    assert!(
        stopped.contains("\nstop=nothing was in scope;"),
        "{stopped}"
    );
    assert!(!stopped.contains("done="), "{stopped}");
    // The completion record must not contradict the stop: nothing analyzed is
    // a refused verification (producer-owned `no_behavior_in_scope`).
    assert!(
        stopped.contains("\nverify=refused|outcome=no_scope|"),
        "{stopped}"
    );
    assert!(!stopped.contains("verify=complete"), "{stopped}");

    // A docs-only diff changed files but none ripr analyzes: also nothing
    // examined, matching the human "Nothing to check" state.
    let mut docs_only = output(Vec::new());
    docs_only.summary.changed_rust_files = 0;
    docs_only.analysis_outcome = Some(outcome(AnalysisOutcomeKind::NoBehavioralCandidates, 1)?);
    assert_eq!(docs_only.summary.changed_rust_files, 0);
    let docs_text = rendered(&docs_only);
    assert!(
        docs_text.contains("\nstop=nothing was analyzed"),
        "{docs_text}"
    );
    assert!(!docs_text.contains("done="), "{docs_text}");
    assert!(docs_text.contains("\nverify=refused|"), "{docs_text}");
    assert!(!docs_text.contains("verify=complete"), "{docs_text}");

    let mut healthy = output(Vec::new());
    healthy.summary.changed_rust_files = 1;
    healthy.analysis_outcome = Some(outcome(AnalysisOutcomeKind::NoBehavioralCandidates, 1)?);
    let done = rendered(&healthy);
    assert!(
        done.contains("\ndone=no changed behavior found in scope"),
        "{done}"
    );
    assert!(!done.contains("stop="), "{done}");
    Ok(())
}

#[test]
fn empty_report_over_unanalyzed_files_stops_instead_of_done() {
    let mut untracked = output(Vec::new());
    untracked.unanalyzed_working_tree = true;
    untracked.untracked_working_tree_source_paths = vec!["src/new.rs".to_string()];
    let text = rendered(&untracked);
    assert!(
        text.contains("\nunanalyzed=uncommitted_edits|fix="),
        "{text}"
    );
    assert!(
        text.contains("\nunanalyzed=untracked|files=src/new.rs|fix=git add -N PATH"),
        "{text}"
    );
    assert!(text.contains("\nstop=changes were not analyzed"), "{text}");
    assert!(!text.contains("done="), "{text}");

    let mut ignored = output(Vec::new());
    ignored.ignored_working_tree_source_paths = vec!["gen/a.rs".to_string()];
    let text = rendered(&ignored);
    assert!(
        text.contains("\nunanalyzed=gitignored|files=gen/a.rs|fix=git add -f -N PATH"),
        "{text}"
    );
    // Gitignored source is disclosed but the shared verification owner never
    // refuses on it, so the clean claim stands (negative control).
    assert!(text.contains("\ndone=no changed behavior"), "{text}");
    assert!(!text.contains("stop=changes were not analyzed"), "{text}");

    // Negative: untracked paths without an unanalyzed or working-tree read
    // are not this run's concern, so a clean report stays `done=`.
    let mut quiet = output(Vec::new());
    quiet.untracked_working_tree_source_paths = vec!["src/new.rs".to_string()];
    let text = rendered(&quiet);
    assert!(!text.contains("unanalyzed="), "{text}");
    assert!(text.contains("\ndone=no changed behavior"), "{text}");
}

#[test]
fn non_current_findings_are_never_listed_as_gaps() {
    let mut base_side = weak_gap("probe:old", 3);
    base_side.source_currentness = SourceCurrentness::BaseDeleted;
    let text = rendered(&output(vec![base_side]));
    assert!(!text.contains("|id=probe:old"), "{text}");
    assert!(
        text.contains("\nstop=every finding is base-side or unresolved"),
        "{text}"
    );
}

#[test]
fn gap_lines_are_bounded_and_the_rest_is_counted_explicitly() {
    let findings: Vec<Finding> = (0..7)
        .map(|index| weak_gap(&format!("probe:g{index}"), index + 1))
        .collect();
    let text = rendered(&output(findings));
    assert_eq!(
        text.matches("\nweakly_exposed|").count(),
        MIN_GAP_LINES,
        "{text}"
    );
    assert!(text.contains(" gaps=7 "), "{text}");
    assert!(
        text.contains("\n+2 more gaps not shown: src/lib.rs:6-7\n"),
        "{text}"
    );
    assert_eq!(
        text.matches("\nt1=").count(),
        1,
        "one shared test row: {text}"
    );
}

/// #14454: the `tK=` row skips a strong related test whose assertion cannot
/// observe the change for a weaker one that does, at equal relation
/// confidence; without that miss the strong row still leads.
#[test]
fn the_test_row_skips_a_strong_row_that_cannot_observe_the_change() {
    let mut gap = weak_gap("probe:g", 12);
    let mut strong = gap.related_tests[0].clone();
    strong.name = "accepts_short_names".to_string();
    strong.oracle_strength = OracleStrength::Strong;
    strong.miss = Some(RelatedTestMiss::AssertionNotObserving);
    gap.related_tests[0].name = "rejects_long_names".to_string();
    gap.related_tests.insert(0, strong);
    let text = rendered(&output(vec![gap.clone()]));
    assert!(
        text.contains("\nt1=tests/t.rs:3 rejects_long_names "),
        "{text}"
    );
    gap.related_tests[0].miss = Some(RelatedTestMiss::MissingExactAssertion);
    let text = rendered(&output(vec![gap]));
    assert!(
        text.contains("\nt1=tests/t.rs:3 accepts_short_names "),
        "{text}"
    );
}

/// #14483 on the #14454 repro: the human `Related test` headline, the JSON
/// oracle summary, the context fix site and the agent `tK=` row all name
/// the observing `rejects_long_names` row over the listed-first, stronger
/// `accepts_short_names` Ok pin that cannot observe the changed error
/// variant. Without the miss, every surface names the Ok pin again.
#[test]
fn every_test_picker_agrees_with_the_test_row_on_the_error_variant_repro() {
    let mut gap = weak_gap("probe:error_variant", 11);
    gap.probe.family = ProbeFamily::ErrorPath;
    gap.related_tests[0].name = "rejects_long_names".to_string();
    gap.related_tests[0].oracle = Some("assert!(parse_name(\"abcdefghij\").is_err());".to_string());
    gap.related_tests[0].miss = Some(RelatedTestMiss::MissingExactAssertion);
    let mut ok_pin = gap.related_tests[0].clone();
    ok_pin.name = "accepts_short_names".to_string();
    ok_pin.line = 8;
    ok_pin.oracle = Some("assert_eq!(parse_name(\"ada\"), Ok(\"ada\".to_string()));".to_string());
    ok_pin.oracle_kind = OracleKind::ExactValue;
    ok_pin.oracle_strength = OracleStrength::Strong;
    ok_pin.miss = Some(RelatedTestMiss::AssertionNotObserving);
    gap.related_tests.insert(0, ok_pin);

    let picks = |gap: &Finding| {
        let check = output(vec![gap.clone()]);
        let agent = rendered(&check);
        let human = crate::output::human::render(&check);
        let headline = human
            .lines()
            .find(|line| line.trim_start().starts_with("Related test"))
            .map(str::to_string)
            .unwrap_or_default();
        let json: serde_json::Value =
            serde_json::from_str(&crate::output::json::render(&check)).unwrap_or_default();
        let summary = json["findings"][0]["oracle_strength"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let fix_site = crate::domain::DiagnosticWitness::selected_related_test(gap)
            .map(|test| test.name.clone())
            .unwrap_or_default();
        (headline, summary, fix_site, agent, human)
    };

    let (headline, summary, fix_site, agent, human) = picks(&gap);
    assert!(
        agent.contains("\nt1=tests/t.rs:3 rejects_long_names "),
        "{agent}"
    );
    assert!(headline.contains("rejects_long_names"), "{human}");
    assert!(!headline.contains("accepts_short_names"), "{human}");
    assert_eq!(
        summary, "weak",
        "the JSON summary describes the observing row"
    );
    assert_eq!(fix_site, "rejects_long_names");

    // Discriminating control: when the Ok pin records an observing miss
    // (`missing_exact_assertion`) instead, every surface names the stronger,
    // listed-first row again.
    gap.related_tests[0].miss = Some(RelatedTestMiss::MissingExactAssertion);
    let (headline, summary, fix_site, agent, human) = picks(&gap);
    assert!(
        agent.contains("\nt1=tests/t.rs:8 accepts_short_names "),
        "{agent}"
    );
    assert!(headline.contains("accepts_short_names"), "{human}");
    assert_eq!(summary, "strong");
    assert_eq!(fix_site, "accepts_short_names");
}

/// A one-row context window and the three check formats must use the same
/// producer-selected test even when a higher-strength row appears first.
#[test]
fn check_formats_and_capped_packet_select_the_same_observer() {
    let mut finding = weak_gap("probe:headline", 12);
    let mut other = finding.related_tests[0].clone();
    other.name = "different_sink".to_string();
    other.line = 9;
    other.oracle_strength = OracleStrength::Strong;
    finding.related_tests[0].name = "observes_change".to_string();
    finding.related_tests[0].miss = None;
    finding
        .evidence
        .push("related_test_observer: tests/t.rs:3".to_string());
    finding.related_tests.insert(0, other);

    let packet = crate::domain::context_packet::ContextPacket::from_finding(
        &finding,
        1,
        Vec::new(),
        std::path::Path::new("."),
    );
    assert_eq!(packet.related_tests.len(), 1);
    assert_eq!(packet.related_tests[0].name, "observes_change");
    assert_eq!(packet.related_tests_total, 2);
    let check = output(vec![finding]);
    let human = crate::output::human::render(&check);
    assert!(
        human
            .lines()
            .any(|line| line.contains("Related test (1 of 2 matched rows)")
                && line.contains("observes_change")),
        "{human}"
    );
    let agent = rendered(&check);
    assert!(
        agent.contains("\nt1=tests/t.rs:3 observes_change "),
        "{agent}"
    );
    let json: serde_json::Value =
        serde_json::from_str(&crate::output::json::render(&check)).unwrap_or_default();
    assert_eq!(json["findings"][0]["oracle_strength"], "weak");
}

/// A capped packet still exposes the proximity row for navigation while its
/// public JSON renderer states that the row cannot identify an observer.
#[test]
fn rendered_packet_preserves_proximity_only_disclosure() -> Result<(), String> {
    use crate::domain::RelationReason;
    let mut finding = weak_gap("probe:proximity", 12);
    finding.related_tests[0].relation_reason = Some(RelationReason::SameTestFile);
    let packet_text = crate::output::json::render_context_packet(
        &finding,
        1,
        &RiprConfig::default(),
        std::path::Path::new("."),
    );
    let packet: serde_json::Value =
        serde_json::from_str(&packet_text).map_err(|err| err.to_string())?;
    assert_eq!(packet["related_tests"][0]["name"], "discount_runs");
    let reasons = packet["missing"]
        .as_array()
        .ok_or("expected missing evidence")?;
    assert!(reasons.iter().any(|reason| {
        reason
            .as_str()
            .is_some_and(|text| text.contains("no established test path"))
    }));
    Ok(())
}

/// #14338: an `error_path` and a `return_value` probe on one changed line
/// with the same class, expression, missing value, test and stages print as
/// one row; `gaps=` counts the row and `folded_gaps=` the extra finding. Any
/// printed difference keeps both rows (fail closed), and the folded finding
/// is never re-listed under `limits=` nor dropped from `verify=`.
#[test]
fn identical_gap_rows_fold_into_one_and_any_difference_keeps_both() {
    let mut error_path = weak_gap("probe:error_path:a", 12);
    error_path.probe.family = ProbeFamily::ErrorPath;
    let mut return_value = weak_gap("probe:return_value:b", 12);
    return_value.probe.family = ProbeFamily::ReturnValue;
    // As on a real `return Err(..)` line, the families word the explanatory
    // prose differently for the same missing value.
    error_path.missing = vec!["No exact error variant discriminator was detected".to_string()];
    return_value.missing = vec!["No strong discriminator was detected".to_string()];
    let text = rendered(&output(vec![error_path.clone(), return_value.clone()]));
    assert_eq!(
        text.matches("\nweakly_exposed|").count(),
        1,
        "identical rows fold: {text}"
    );
    assert!(
        text.contains(" findings=2 gaps=1 folded_gaps=1 "),
        "header counts the row and the folded finding: {text}"
    );
    assert!(
        text.contains("|id=probe:error_path:a\n"),
        "the first finding in triage order keeps the row: {text}"
    );
    assert!(
        !text.contains("limits="),
        "a folded gap is still a gap, not a limit: {text}"
    );
    assert!(
        text.contains("verify=refused|outcome=") && text.contains("|findings=2|exposed=0|"),
        "verification still counts every finding: {text}"
    );

    // Same line, but a different missing value: two tests to write.
    let mut other_missing = return_value.clone();
    other_missing.activation.missing_discriminators[0].value = "pct == 49".to_string();
    let text = rendered(&output(vec![error_path.clone(), other_missing]));
    assert_eq!(text.matches("\nweakly_exposed|").count(), 2, "{text}");
    assert!(text.contains(" gaps=2 "), "{text}");
    assert!(!text.contains("folded_gaps="), "{text}");

    // Two long expressions that print the same clipped text still differ.
    let long = "x".repeat(120);
    let mut long_a = error_path.clone();
    long_a.probe.expression = format!("{long}a");
    let mut long_b = return_value.clone();
    long_b.probe.expression = format!("{long}b");
    let text = rendered(&output(vec![long_a, long_b]));
    assert_eq!(
        text.matches("\nweakly_exposed|").count(),
        2,
        "the fold compares unclipped text: {text}"
    );

    // A second missing value the row does not print still keeps both rows.
    let mut second_missing = return_value.clone();
    let mut extra = second_missing.activation.missing_discriminators[0].clone();
    extra.value = "pct == 51".to_string();
    second_missing.activation.missing_discriminators.push(extra);
    let text = rendered(&output(vec![error_path.clone(), second_missing]));
    assert_eq!(text.matches("\nweakly_exposed|").count(), 2, "{text}");

    // The same value with a different discriminator shape is a different test.
    let mut other_shape = return_value.clone();
    other_shape.activation.missing_discriminators[0].shape = DiscriminatorShape::Other;
    let text = rendered(&output(vec![error_path.clone(), other_shape]));
    assert_eq!(text.matches("\nweakly_exposed|").count(), 2, "{text}");

    // The same value flowing to a different sink is a different test.
    let mut other_sink = return_value.clone();
    other_sink.activation.missing_discriminators[0].flow_sink = Some(FlowSinkFact {
        kind: FlowSinkKind::ErrorVariant,
        text: "Err(DiscountError::Range)".to_string(),
        line: 12,
        owner: None,
    });
    let text = rendered(&output(vec![error_path.clone(), other_sink]));
    assert_eq!(text.matches("\nweakly_exposed|").count(), 2, "{text}");

    // The same value drafted against a different boundary call is a different
    // test.
    let mut other_draft = return_value.clone();
    other_draft.activation.missing_discriminators[0].drafted_boundary =
        Some(DraftedBoundaryAssertion {
            arguments: vec!["50".to_string(), "100".to_string()],
            expected: None,
        });
    let text = rendered(&output(vec![error_path.clone(), other_draft]));
    assert_eq!(text.matches("\nweakly_exposed|").count(), 2, "{text}");

    // A different strongest related test keeps both rows.
    let mut other_test = return_value.clone();
    other_test.related_tests[0].name = "discount_other".to_string();
    let text = rendered(&output(vec![error_path.clone(), other_test]));
    assert_eq!(text.matches("\nweakly_exposed|").count(), 2, "{text}");

    // Without discriminator facts, the printed `missing=` is the prose, so
    // different prose keeps both rows.
    let mut prose_a = error_path.clone();
    prose_a.activation.missing_discriminators.clear();
    let mut prose_b = return_value.clone();
    prose_b.activation.missing_discriminators.clear();
    let text = rendered(&output(vec![prose_a, prose_b]));
    assert_eq!(text.matches("\nweakly_exposed|").count(), 2, "{text}");

    // Same row text on another line is a different edit.
    let mut other_line = return_value.clone();
    other_line.probe.location = SourceLocation::new("src/lib.rs", 13, 1);
    let text = rendered(&output(vec![error_path.clone(), other_line]));
    assert_eq!(text.matches("\nweakly_exposed|").count(), 2, "{text}");

    // Same row, different stage evidence: the stages row differs.
    let mut other_stage = return_value;
    other_stage.ripr.propagate = StageEvidence::new(StageState::Unknown, Confidence::Low, "p");
    let text = rendered(&output(vec![error_path, other_stage]));
    assert_eq!(text.matches("\nweakly_exposed|").count(), 2, "{text}");
}

#[test]
fn rendering_is_deterministic_and_smaller_than_the_full_human_report() {
    let out = output(vec![weak_gap("probe:a", 2), weak_gap("probe:b", 5)]);
    let agent = rendered(&out);
    assert_eq!(agent, rendered(&out));
    let full = super::render_full_with_config(&out, &RiprConfig::default());
    assert!(
        agent.len() * 2 < full.len(),
        "agent {} vs human-full {}",
        agent.len(),
        full.len()
    );
}

#[test]
fn fields_cannot_forge_a_record_boundary() {
    let mut gap = weak_gap("probe:a", 2);
    gap.probe.expression = "a | b\nc".to_string();
    let text = rendered(&output(vec![gap]));
    let line = text.lines().nth(1).unwrap_or_default();
    assert_eq!(
        line.matches("|").count() - line.matches("\\|").count(),
        5,
        "{line}"
    );
    assert!(line.contains("a \\| b c"), "{line}");
}

#[test]
fn vocabulary_stays_static_and_advisory() {
    let text = rendered(&output(vec![weak_gap("probe:a", 2)]));
    // Built from fragments so the repository-wide prose gate does not flag
    // the list itself; the rendered report must contain none of these.
    let banned = [
        ["kil", "led"],
        ["surv", "ived"],
        ["unte", "sted"],
        ["pro", "ven"],
        ["adeq", "uate"],
    ];
    for parts in banned {
        let word = parts.concat();
        assert!(!text.contains(&word), "{word} in {text}");
    }
    assert!(text.contains("static-advisory"), "{text}");
}

#[test]
fn format_name_parses_and_stays_diff_scoped() {
    use crate::app::OutputFormat;
    assert_eq!(
        OutputFormat::parse_cli_name("agent"),
        Some(OutputFormat::Agent)
    );
    assert!(!OutputFormat::Agent.is_repo_scope());
    assert_eq!(OutputFormat::Agent.primary_cli_name(), "agent");
    // Negative: near-miss spellings and the repo packet format do not alias it.
    for other in ["agents", "agent-json", "agent-text", "Agent"] {
        assert_eq!(OutputFormat::parse_cli_name(other), None, "{other}");
    }
}

// ---- `ripr explain --format agent` (#12104) ----

fn explained(finding: &Finding) -> String {
    render_finding(
        finding,
        std::path::Path::new("repo"),
        "ripr context --root repo --at probe:a",
        false,
    )
}

#[test]
fn explain_agent_gap_is_one_record_one_test_open_terminal_and_context_next() {
    let text = explained(&weak_gap("probe:a", 2));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        vec![
            "#ripr explain agent static-advisory class=weakly_exposed",
            "weakly_exposed|src/lib.rs:2|pct >= 50|missing=pct == 50|test=t1|id=probe:a",
            // RIPR-SPEC-0429: the staged-evidence states follow the record.
            "stages=reach:yes,infect:weak,propagate:yes,observe:yes,discriminate:weak",
            "t1=tests/t.rs:3 discount_runs relational_check `assert!(discount(10, 100) > 0);` miss=weak_assertion",
            "open=a test-side gap remains: no related test is shown to notice this change; static advisory, not runtime proof",
            "next=ripr context --root repo --at probe:a",
        ]
    );
}

/// A `missing=-` gap (no concrete discriminator, one related test): the row
/// lacks the owner and the pre-change text, so the explain projection prints
/// them and drops the `next=` pointer to a JSON packet that would add nothing.
fn undiscriminated_gap() -> Finding {
    let mut gap = weak_gap("probe:a", 2);
    gap.activation.missing_discriminators.clear();
    gap.probe.owner = Some(crate::domain::SymbolId(
        "src/lib.rs::round_to_nickel".to_string(),
    ));
    gap.probe.before = Some("cents / 5 * 5".to_string());
    gap.probe.expression = "(cents + 2) / 5 * 5".to_string();
    gap
}

#[test]
fn explain_agent_undiscriminated_gap_carries_owner_and_before_and_skips_context() {
    let text = explained(&undiscriminated_gap());
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.contains(&"owner=round_to_nickel"), "{text}");
    assert!(lines.contains(&"before=cents / 5 * 5"), "{text}");
    assert!(
        lines.iter().any(|l| l.starts_with("open=a test-side")),
        "{text}"
    );
    assert!(!text.contains("next="), "{text}");
}

/// `missing=-` alone gives an agent nothing to write. The record carries the
/// step default `check` output prints for the same finding.
#[test]
fn explain_agent_rust_gap_without_a_value_says_which_test_to_write() {
    let mut gap = undiscriminated_gap();
    gap.probe.family = ProbeFamily::CallDeletion;
    let text = explained(&gap);
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines.contains(&"advice=Write this test by hand: call the function, then assert the visible change the changed call makes (a changed value, state, or output)"),
        "{text}"
    );
    assert!(!text.contains("not_credited="), "{text}");
    // A gap with a value to assert names it on the record instead.
    assert!(!explained(&weak_gap("probe:a", 2)).contains("advice="));
    // No test-writing step where default output offers none.
    let mut deleted = undiscriminated_gap();
    deleted.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    assert!(!explained(&deleted).contains("advice="));
}

#[test]
fn explain_agent_typescript_gap_carries_its_missing_check_beside_the_value() {
    let mut gap = preview_weak_gap("probe:a", 2);
    gap.language = Some(crate::domain::LanguageId::TypeScript);
    gap.probe.location.file = "src/round.ts".into();
    gap.missing = vec!["Add a case whose input changes the prefix.".to_string()];
    let text = explained(&gap);
    assert!(text.contains("|missing=pct == 50|"), "{text}");
    assert!(
        text.contains("\nadvice=Add a case whose input changes the prefix\n"),
        "{text}"
    );

    // ripr did not follow the related tests, so it cannot say what they miss.
    gap.evidence.push(format!(
        "{}line_shape_unrecognised",
        crate::domain::UNTIED_STRONG_ORACLE_PREFIX
    ));
    let text = explained(&gap);
    assert!(
        text.contains("cannot tell whether an existing test"),
        "{text}"
    );
    assert!(!text.contains("advice="), "{text}");
}

/// The reader wrote an assertion ripr could not use: the record says which one
/// and why, as `Not credited` does in human output.
#[test]
fn explain_agent_names_the_assertion_it_did_not_credit() {
    let mut gap = undiscriminated_gap();
    gap.evidence.push(format!(
        "{}`assert_eq!(f(1), 2)` sits after a `break`",
        crate::domain::ASSERTION_NOT_CREDITED_PREFIX
    ));
    assert!(
        explained(&gap).contains("\nnot_credited=`assert_eq!(f(1), 2)` sits after a `break`\n"),
        "{}",
        explained(&gap)
    );
}

#[test]
fn explain_agent_keeps_context_pointer_when_the_packet_holds_more() {
    // A concrete missing discriminator: its reason and observed inputs live
    // only in the packet.
    let mut with_missing = undiscriminated_gap();
    with_missing.activation.missing_discriminators =
        weak_gap("probe:a", 2).activation.missing_discriminators;
    assert!(explained(&with_missing).contains("\nnext=ripr context "));
    // More than one related test: the packet lists the rest.
    let mut many = undiscriminated_gap();
    many.related_tests_matched_total = Some(3);
    assert!(explained(&many).contains("\nnext=ripr context "));
    // A finding that is not an open test-side gap keeps the pointer.
    let mut done = finding("probe:ok", ExposureClass::Exposed, 4);
    done.probe.owner = Some(crate::domain::SymbolId("src/lib.rs::f".to_string()));
    assert!(explained(&done).contains("\nnext=ripr context "));
}

/// `count` retained related tests on an undiscriminated gap: the fixture's own
/// weak row first, then exact-value rows `pins_1`, `pins_2`, ...
fn gap_with_related_tests(count: usize) -> Finding {
    let mut gap = undiscriminated_gap();
    let template = gap.related_tests[0].clone();
    for n in 1..count {
        let mut test = template.clone();
        test.name = format!("pins_{n}");
        test.line = 10 * n;
        test.oracle = Some(format!("assert_eq!(round_to_nickel({n}), 0);"));
        test.oracle_kind = OracleKind::ExactValue;
        test.oracle_strength = OracleStrength::Strong;
        test.miss = Some(RelatedTestMiss::ObservationUnconfirmed);
        gap.related_tests.push(test);
    }
    gap.activation.observed_values = vec![crate::domain::ValueFact {
        line: 3,
        text: "f(7)".to_string(),
        value: "cents = 7".to_string(),
        context: crate::domain::ValueContext::FunctionArgument,
    }];
    gap
}

#[test]
fn explain_agent_lists_every_retained_related_test_in_place_of_the_context_pointer() {
    let text = explained(&gap_with_related_tests(3));
    let rows: Vec<&str> = text.lines().filter(|l| l.starts_with('t')).collect();
    assert_eq!(
        rows,
        vec![
            "t1=tests/t.rs:3 discount_runs relational_check `assert!(discount(10, 100) > 0);` miss=weak_assertion",
            "t2=tests/t.rs:10 pins_1 exact_value `assert_eq!(round_to_nickel(1), 0);` miss=observation_unconfirmed",
            "t3=tests/t.rs:20 pins_2 exact_value `assert_eq!(round_to_nickel(2), 0);` miss=observation_unconfirmed",
        ],
        "{text}"
    );
    // The record still names only its own headline test.
    assert!(text.contains("|test=t1|"), "{text}");
    assert!(!text.contains("next="), "{text}");
    // The packet's observed values come with the rows.
    assert!(
        text.lines()
            .any(|l| l == "seen=cents = 7 (function_argument)"),
        "{text}"
    );
    // The cap itself is still inline.
    let at_cap = explained(&gap_with_related_tests(MAX_EXPLAIN_TESTS));
    assert!(
        at_cap.contains(&format!("\nt{MAX_EXPLAIN_TESTS}=")),
        "{at_cap}"
    );
    assert!(!at_cap.contains("next="), "{at_cap}");
}

#[test]
fn explain_agent_keeps_the_context_pointer_past_the_related_test_cap_or_display_limit() {
    // One row past the cap: the packet lists them, and only the headline row prints.
    let over = explained(&gap_with_related_tests(MAX_EXPLAIN_TESTS + 1));
    assert!(over.contains("\nnext=ripr context "), "{over}");
    assert!(over.contains("\nt1="), "{over}");
    assert!(!over.contains("\nt2="), "{over}");
    assert!(!over.contains("seen="), "{over}");
    // Rows the producer matched but did not retain live only in the packet.
    let mut cut = gap_with_related_tests(2);
    cut.related_tests_matched_total = Some(3);
    let cut = explained(&cut);
    assert!(cut.contains("\nnext=ripr context "), "{cut}");
    assert!(!cut.contains("\nt2="), "{cut}");
    // A concrete missing discriminator keeps the pointer whatever the count.
    let mut with_missing = gap_with_related_tests(2);
    with_missing.activation.missing_discriminators =
        weak_gap("probe:a", 2).activation.missing_discriminators;
    let with_missing = explained(&with_missing);
    assert!(
        with_missing.contains("\nnext=ripr context "),
        "{with_missing}"
    );
    assert!(!with_missing.contains("\nt2="), "{with_missing}");
}

#[test]
fn explain_agent_prints_observed_inputs_only_when_it_drops_the_context_pointer() {
    let fact_in = |value: &str, context| crate::domain::ValueFact {
        line: 3,
        text: format!("f({value})"),
        value: value.to_string(),
        context,
    };
    let fact = |value: &str| fact_in(value, crate::domain::ValueContext::FunctionArgument);
    let mut gap = undiscriminated_gap();
    assert!(!explained(&gap).contains("seen="), "no values, no line");
    // An assertion expectation is labeled apart from an exercised input.
    gap.activation.observed_values = vec![
        fact("cents = 7"),
        fact_in("6", crate::domain::ValueContext::AssertionArgument),
    ];
    let text = explained(&gap);
    assert!(
        text.lines()
            .any(|l| l == "seen=cents = 7 (function_argument); 6 (assertion_argument)"),
        "{text}"
    );
    assert!(!text.contains("next="), "{text}");
    gap.activation.observed_values = (0..8).map(|n| fact(&n.to_string())).collect();
    let text = explained(&gap);
    assert!(
        text.lines().any(|l| l
            == "seen=0 (function_argument); 1 (function_argument); 2 (function_argument); \
                3 (function_argument); 4 (function_argument); 5 (function_argument) (+2 more)"),
        "{text}"
    );
    // When the pointer stays, the packet carries the values; no seen= line.
    gap.related_tests_matched_total = Some(3);
    let text = explained(&gap);
    assert!(!text.contains("seen="), "{text}");
    assert!(text.contains("\nnext=ripr context "), "{text}");
}

#[test]
fn explain_agent_before_line_is_omitted_when_it_repeats_the_expression() {
    let mut gap = undiscriminated_gap();
    gap.probe.before = Some(gap.probe.expression.clone());
    assert!(!explained(&gap).contains("before="));
    gap.probe.owner = None;
    assert!(!explained(&gap).contains("owner="));
}

#[test]
fn explain_agent_exposed_finding_is_done_not_open() {
    let text = explained(&finding("probe:ok", ExposureClass::Exposed, 4));
    assert!(text.lines().any(|line| line.starts_with("done=")), "{text}");
    assert!(!text.contains("open="), "{text}");
    assert!(!text.contains("stop="), "{text}");
    assert!(text.contains("|missing=-|test=-|"), "{text}");
}

#[test]
fn explain_agent_limited_finding_stops_and_names_the_limit_without_a_gap_claim() {
    let mut limited_weak = weak_gap("probe:limited", 4);
    limited_weak.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    limited_weak.related_tests[0].oracle_strength = OracleStrength::Strong;
    let text = explained(&limited_weak);
    assert!(
        text.lines()
            .any(|line| line == "limit=rust_transitive_reach_unresolved"),
        "{text}"
    );
    assert!(text.lines().any(|line| line.starts_with("stop=")), "{text}");
    // Discriminating negative: a limited finding is not a gap, so the missing
    // value must not be offered as something to assert.
    assert!(!text.contains("|missing=pct == 50|"), "{text}");
    assert!(!text.contains("open="), "{text}");
}

#[test]
fn explain_agent_reach_limit_requires_exact_contributing_weak_test_binding() {
    use crate::domain::{RelatedTestRole, RelationReason};

    let mut limited = reach_limited_weak("probe:binding", 264);
    limited.related_tests[0].name = "unrelated_same_file".to_string();
    limited.related_tests[0].file = PathBuf::from("src/lib.rs");
    let mut bound = limited.related_tests[0].clone();
    bound.name = "discount_smoke".to_string();
    bound.oracle = Some("assert!(discount(10, 100).is_ok());".to_string());
    bound.oracle_kind = OracleKind::SmokeOnly;
    bound.oracle_strength = OracleStrength::Smoke;
    bound.relation_reason = Some(RelationReason::DirectOwnerCall);
    bound.role = RelatedTestRole::ExaminedOnly;
    limited.related_tests.push(bound);

    for reason in [
        None,
        Some(RelationReason::SameTestFile),
        Some(RelationReason::OwnerNamedTest),
        Some(RelationReason::SeamCalleeCall),
    ] {
        limited.related_tests[0].relation_reason = reason;
        let text = explained(&limited);
        assert!(text.contains("\nstop="), "{reason:?}: {text}");
        assert!(!text.contains("\nopen="), "{reason:?}: {text}");
        assert!(
            text.contains("\nlimit=rust_transitive_reach_unresolved\n"),
            "{text}"
        );
    }

    limited.related_tests[1].role = RelatedTestRole::Contributing;
    let text = explained(&limited);
    assert!(
        text.contains("\nopen=a static limit leaves reach unconfirmed"),
        "{text}"
    );
    assert!(!text.contains("\nstop="), "{text}");
    assert!(text.contains(" discount_smoke "), "{text}");
    assert!(!text.contains("unrelated_same_file"), "{text}");
}

#[test]
fn explain_agent_reach_limit_with_weak_row_is_open_without_a_missing_value() {
    let text = explained(&reach_limited_weak("probe:fortnight", 264));
    assert!(
        text.lines()
            .any(|line| line.starts_with("open=a static limit leaves reach unconfirmed")),
        "{text}"
    );
    assert!(text.contains("|missing=-|test=t1|"), "{text}");
}

/// #13277: a preview-language finding with a producer-recorded missing
/// discriminator and a weak related test must not be told "nothing more is
/// fixable"; the discriminator and test stay visible, advisory only.
fn preview_weak_gap(id: &str, line: usize) -> Finding {
    let mut f = weak_gap(id, line);
    f.language_status = Some(crate::domain::LanguageStatus::Preview);
    f
}

#[test]
fn explain_agent_preview_weak_gap_keeps_the_discriminator_and_test_open() {
    let text = explained(&preview_weak_gap("probe:a", 2));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[1],
        "weakly_exposed|src/lib.rs:2|pct >= 50|missing=pct == 50|test=t1|id=probe:a"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("open=preview-language evidence is advisory")),
        "{text}"
    );
    assert!(!text.contains("nothing more is fixable"), "{text}");
    assert!(!text.contains("offers no guided repair"), "{text}");
    assert!(!text.contains("\nstop="), "{text}");
    assert!(
        text.contains("static advisory, not runtime proof"),
        "{text}"
    );
    assert_eq!(
        lines.last().copied(),
        Some("next=ripr context --root repo --at probe:a")
    );
}

/// #20570: when ripr could not follow the existing tests, both agent surfaces
/// say so and send the agent to those tests. With no `missing=` value the row is
/// a limit, not a counted gap, so the documented loop ends in a report instead
/// of a new test; with one, it stays counted and the look comes first.
#[test]
fn unfollowed_existing_tests_are_a_limit_to_read_not_a_gap_to_write_for() {
    let untied = format!(
        "{}line_shape_unrecognised",
        crate::domain::UNTIED_STRONG_ORACLE_PREFIX
    );
    let mut unread = preview_weak_gap("probe:a", 2);
    unread.activation.missing_discriminators.clear();
    // Control: the same finding without the producer's marker stays a gap.
    let control = rendered(&output(vec![unread.clone()]));
    assert!(control.contains(" unconfirmed_gaps=1 "), "{control}");
    assert!(!control.contains("could not follow"), "{control}");

    let mut helper = unread.clone();
    helper.missing = vec![format!(
        "the related tests {} (for example `test_a`)",
        crate::domain::PYTHON_HELPER_ONLY_REACH_MARKER
    )];
    unread.evidence.push(untied.clone());
    for finding in [unread, helper] {
        let check = rendered(&output(vec![finding.clone()]));
        assert!(!check.contains("unconfirmed_gaps="), "{check}");
        assert!(check.contains(" weakly_exposed=1"), "{check}");
        assert!(check.contains("limits=weakly_exposed:1"), "{check}");
        for text in [check, explained(&finding)] {
            assert!(
                text.contains("\nstop=ripr could not follow the existing tests to this change"),
                "{text}"
            );
            assert!(text.contains("add a test only if none checks"), "{text}");
        }
    }

    let mut with_value = preview_weak_gap("probe:a", 2);
    with_value.evidence.push(untied);
    let check = rendered(&output(vec![with_value.clone()]));
    assert!(check.contains(" unconfirmed_gaps=1 "), "{check}");
    assert!(
        check.contains("check the related tests for the missing= input before adding a test"),
        "{check}"
    );
    let explain = explained(&with_value);
    assert!(explain.contains("|missing=pct == 50|"), "{explain}");
    assert!(
        explain.contains("cannot tell whether an existing test already covers this change"),
        "{explain}"
    );
    assert!(!explain.contains("asserts too weakly"), "{explain}");
}

/// #22151: a strong Python assertion ripr read but could not judge is unread
/// for the human wording, yet stays a counted gap here: some are real gaps.
#[test]
fn an_unconfirmed_python_assertion_stays_an_unconfirmed_gap() {
    use crate::output::gap_vocabulary::{
        ADD_TEST_BY_HAND, CHECK_EXISTING_TESTS_FIRST, INSPECT_BOUNDARY_INPUTS,
        existing_check_unread, python_manual_step,
    };
    let mut finding = preview_weak_gap("probe:a", 2);
    finding.activation.missing_discriminators.clear();
    assert!(!existing_check_unread(&finding));
    assert_eq!(
        python_manual_step(&finding.missing, ADD_TEST_BY_HAND),
        ADD_TEST_BY_HAND
    );
    finding.missing = vec![format!(
        "A strong Python oracle reaches `a`, but {}.",
        crate::domain::PYTHON_UNCONFIRMED_ORACLE_MARKER
    )];
    assert!(existing_check_unread(&finding));
    assert_eq!(
        python_manual_step(&finding.missing, ADD_TEST_BY_HAND),
        CHECK_EXISTING_TESTS_FIRST
    );
    assert_eq!(
        python_manual_step(&finding.missing, INSPECT_BOUNDARY_INPUTS),
        INSPECT_BOUNDARY_INPUTS
    );
    let check = rendered(&output(vec![finding]));
    assert!(check.contains(" unconfirmed_gaps=1 "), "{check}");
    assert!(!check.contains("this is not a gap"), "{check}");
}

#[test]
fn explain_agent_preview_controls_stay_closed_without_established_evidence() {
    // No producer-recorded discriminator: still the honest stop.
    let mut bare = preview_weak_gap("probe:a", 2);
    bare.activation.missing_discriminators.clear();
    let text = explained(&bare);
    assert!(text.contains("\nstop="), "{text}");
    assert!(!text.contains("open="), "{text}");
    // No weak related test: nothing to point at.
    let mut no_test = preview_weak_gap("probe:a", 2);
    no_test.related_tests.clear();
    let text = explained(&no_test);
    assert!(text.contains("\nstop="), "{text}");
    assert!(!text.contains("open="), "{text}");
    // Exposed preview finding is not a gap.
    let mut exposed = preview_weak_gap("probe:a", 2);
    exposed.class = ExposureClass::Exposed;
    assert!(!explained(&exposed).contains("open="));
    // Static limit and non-current source keep their stops.
    let mut limited = preview_weak_gap("probe:a", 2);
    limited.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    assert!(!explained(&limited).contains("open="));
    let mut moved = preview_weak_gap("probe:a", 2);
    moved.source_currentness = SourceCurrentness::MovedOrRenamed;
    assert!(!explained(&moved).contains("open="));
    // Suppressed stays suppressed.
    let suppressed = render_finding(
        &preview_weak_gap("probe:a", 2),
        std::path::Path::new("repo"),
        "ripr context --at probe:a",
        true,
    );
    assert!(!suppressed.contains("open="), "{suppressed}");
    // An opaque preview finding (unsupported evidence class) is not a gap:
    // it keeps its stop and never projects an open= test-side action.
    let mut opaque = preview_weak_gap("probe:a", 2);
    opaque.class = ExposureClass::StaticUnknown;
    let text = explained(&opaque);
    assert!(text.contains("\nstop="), "{text}");
    assert!(!text.contains("open="), "{text}");
}

/// #13277 check surface: a run whose only finding is a preview weak gap still
/// stops (no test-side gap is offered), but the bounded record must project
/// the producer-owned discriminator and the related test, and the terminal
/// must not claim nothing more is fixable while the guided repair route is
/// unavailable (`agent card` refuses these seams with `seam_not_found`).
#[test]
fn check_agent_preview_only_run_projects_the_discriminator_and_stops_advisory() {
    let text = rendered(&output(vec![preview_weak_gap("probe:a", 2)]));
    assert!(text.contains(" gaps=0 "), "{text}");
    assert!(
        text.contains("weakly_exposed|src/lib.rs:2|pct >= 50|missing=pct == 50|test=t1|id=probe:a"),
        "{text}"
    );
    assert!(text.contains("t1=tests/t.rs:3 discount_runs"), "{text}");
    assert!(
        text.contains(
            "stop=preview-language evidence is advisory only and offers no guided repair route"
        ),
        "{text}"
    );
    assert!(
        text.contains("an independent test-side improvement may still be possible"),
        "{text}"
    );
    assert!(
        text.contains("static advisory, not runtime proof"),
        "{text}"
    );
    // Negative assertions: the old misleading terminal and the hidden
    // discriminator are both rejected, not just a new phrase searched for.
    assert!(
        !text.contains("nothing more is fixable from the test side"),
        "{text}"
    );
    assert!(!text.contains("nothing more is fixable"), "{text}");
    assert!(!text.contains("|missing=-|"), "{text}");
    assert!(text.contains("limits=weakly_exposed:1"), "{text}");
    assert!(
        text.lines()
            .any(|line| line == "next=ripr explain --format agent probe:a"),
        "{text}"
    );
    // The explain drill-in for the same finding keeps the open= advisory.
    let drill = explained(&preview_weak_gap("probe:a", 2));
    assert!(
        drill.contains("open=preview-language evidence is advisory"),
        "{drill}"
    );
    assert!(!drill.contains("nothing more is fixable"), "{drill}");
}

/// A preview run whose only finding already reads exposed (the agent's new
/// test closed it) ends with `done=`, not the advisory `stop=` that says a
/// test-side improvement "may still be possible". Negative control: the weak
/// preview gap above keeps its `stop=`.
#[test]
fn check_agent_exposed_preview_finding_reads_done_not_stop() {
    let mut exposed = preview_weak_gap("probe:a", 2);
    exposed.class = ExposureClass::Exposed;
    exposed.activation.missing_discriminators.clear();
    let text = rendered(&output(vec![exposed]));
    assert!(text.contains(" exposed=1"), "{text}");
    assert!(
        text.contains(
            "\ndone=preview-language evidence is advisory only; a related test appears to observe this change, so there is no test-side gap to fix"
        ),
        "{text}"
    );
    assert!(!text.contains("\nstop="), "{text}");
    assert!(!text.contains("open="), "{text}");
    assert!(!text.contains("may still be possible"), "{text}");
    let weak = rendered(&output(vec![preview_weak_gap("probe:a", 2)]));
    assert!(weak.contains("\nstop=preview-language"), "{weak}");
    assert!(!weak.contains("\ndone="), "{weak}");
    // The explain drill-in for the same exposed preview finding agrees.
    let mut exposed = preview_weak_gap("probe:a", 2);
    exposed.class = ExposureClass::Exposed;
    exposed.activation.missing_discriminators.clear();
    let drill = explained(&exposed);
    assert!(
        drill.contains("\ndone=preview-language evidence is advisory only; a related test appears to notice this change"),
        "{drill}"
    );
    assert!(!drill.contains("\nstop="), "{drill}");
    assert!(!drill.contains("co-located test"), "{drill}");
    // A static-limited exposed preview finding fails closed on both surfaces.
    let mut limited = preview_weak_gap("probe:a", 2);
    limited.class = ExposureClass::Exposed;
    limited.activation.missing_discriminators.clear();
    limited.static_limit_kind = Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved);
    let limited_check = rendered(&output(vec![limited.clone()]));
    assert!(!limited_check.contains("\ndone="), "{limited_check}");
    let limited_drill = explained(&limited);
    assert!(!limited_drill.contains("\ndone="), "{limited_drill}");
}

/// A preview finding without a producer-established discriminator has nothing
/// to project in `missing=` (#13594): it still prints a row, with `limit=`
/// in place of `missing=`, and the terminal stays the honest advisory stop.
#[test]
fn check_agent_preview_finding_without_a_discriminator_prints_a_limit_row() {
    let mut bare = preview_weak_gap("probe:a", 2);
    bare.activation.missing_discriminators.clear();
    let text = rendered(&output(vec![bare]));
    assert!(
        text.contains("weakly_exposed|src/lib.rs:2|") && !text.contains("limit="),
        "{text}"
    );
    assert!(!text.contains("missing="), "{text}");
    assert!(
        text.contains("stop=preview-language evidence is advisory only"),
        "{text}"
    );
    assert!(!text.contains("nothing more is fixable"), "{text}");
}

/// #13594 positive cap: preview findings that carry a discriminator keep their
/// records, capped at the floor with the rest counted.
#[test]
fn preview_limited_records_with_discriminators_cap_and_count_the_rest() {
    let total = MIN_GAP_LINES + 2;
    let findings: Vec<Finding> = (0..total)
        .map(|index| preview_weak_gap(&format!("probe:pv{index}"), 10 + index))
        .collect();
    let text = rendered(&output(findings));
    assert!(text.contains(" gaps=0 "), "{text}");
    assert!(
        text.matches("|missing=pct == 50|").count() == MIN_GAP_LINES,
        "{text}"
    );
    assert!(
        text.contains("\n+2 more unconfirmed gaps not shown: src/lib.rs:15-16\n"),
        "{text}"
    );
}

/// #21275: hidden unconfirmed gaps, which the header counts, are not lumped
/// with the hidden findings ripr could not judge at all.
#[test]
fn hidden_unconfirmed_gaps_are_named_apart_from_other_limited_findings() {
    let mut findings: Vec<Finding> = (0..MIN_GAP_LINES + 1)
        .map(|index| preview_weak_gap(&format!("probe:pv{index}"), 10 + index))
        .collect();
    let mut unreached = preview_weak_gap("probe:none", 40);
    unreached.class = ExposureClass::NoStaticPath;
    unreached.activation.missing_discriminators.clear();
    findings.push(unreached);
    let text = rendered(&output(findings));
    assert!(text.contains(" unconfirmed_gaps=6 "), "{text}");
    assert!(
        text.contains(
            "\n+1 more unconfirmed gaps not shown: src/lib.rs:15\n\
             +1 more limited findings not shown: src/lib.rs:40\n"
        ),
        "{text}"
    );
}

/// #13594 review: with a static-limited finding beside a preview finding that
/// carries a discriminator, `next=` drills into the printed record, not the
/// unprinted static-limited one.
#[test]
fn mixed_limited_run_orders_discriminator_rows_first() {
    for order in [false, true] {
        let mut findings = vec![
            finding("probe:np", ExposureClass::NoStaticPath, 1),
            preview_weak_gap("probe:pv", 2),
        ];
        if order {
            findings.reverse();
        }
        let text = rendered(&output(findings));
        assert!(text.contains(" gaps=0 "), "{text}");
        assert!(text.contains("|missing=pct == 50|"), "{text}");
        assert!(text.contains("|id=probe:pv"), "{text}");
        // The limited finding without a discriminator is named too, after
        // the one that carries a discriminator, whatever the input order.
        let pv = text.find("|id=probe:pv").unwrap_or(usize::MAX);
        let np = text.find("|id=probe:np").unwrap_or(0);
        assert!(pv < np, "{text}");
        assert!(text.contains("|test=-|id=probe:np"), "{text}");
        assert!(
            text.lines()
                .any(|line| line == "next=ripr explain --format agent probe:pv"),
            "{text}"
        );
    }
}

/// #13339 review (thread 1): a preview finding can also be static-limited —
/// an opaque class or a named limitation — while still carrying a producer
/// discriminator. The explain surface keeps `missing=-` for those (the
/// `with_missing` projection only follows `open=` terminals), so the check
/// surface's limited records must not project the discriminator either;
/// otherwise the two compact surfaces would disagree about the same fact and
/// a limitation would read as an actionable value.
#[test]
fn check_agent_static_limited_preview_finding_prints_no_record() {
    let mut opaque = preview_weak_gap("probe:a", 2);
    opaque.class = ExposureClass::StaticUnknown;
    let mut named = preview_weak_gap("probe:a", 2);
    named.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    for variant in [opaque, named] {
        // Both variants are static-limited while preview and still carrying
        // the producer discriminator.
        assert!(!variant.activation.missing_discriminators.is_empty());
        let text = rendered(&output(vec![variant.clone()]));
        // The static limit withholds the discriminator: the row names the
        // limit instead of `missing=`.
        assert!(
            !text.contains("|missing=") && text.contains("|id=probe:a"),
            "a static-limited preview finding prints a limit row, not missing=:\n{text}"
        );
        assert!(!text.contains("missing=pct == 50"), "{text}");
        // The explain drill-in for the same finding agrees: missing stays
        // hidden behind the static limitation, on a stop terminal.
        let drill = explained(&variant);
        assert!(drill.contains("|missing=-|"), "{drill}");
        assert!(drill.contains("\nstop="), "{drill}");
        assert!(!drill.contains("open="), "{drill}");
    }
}

/// A Python preview weak gap with the producer's repair-card evidence lines,
/// so `python_repair_card` accepts it and the shared route decision can
/// recommend a guided repair start for it.
fn python_card_gap(id: &str) -> Finding {
    let mut gap = preview_weak_gap(id, 2);
    gap.language = Some(crate::domain::LanguageId::Python);
    gap.canonical_gap = Some(crate::domain::FindingCanonicalGap {
        id: "gap:python:src/lib.rs:pricing:predicate_boundary:predicate:pct==50".to_string(),
        language: "python".to_string(),
        file: "src/lib.rs".to_string(),
        owner: "pricing".to_string(),
        behavior_kind: "predicate_boundary".to_string(),
        probe_kind: "predicate".to_string(),
        normalized_discriminator: "pct==50".to_string(),
    });
    gap.evidence = vec![
        "suggested_test_file: tests/t.rs".to_string(),
        "suggested_test_name: discount_runs".to_string(),
        "suggested_test_node_id: tests/t.rs::discount_runs".to_string(),
        "suggested_verify_command: python -m pytest tests/t.rs::discount_runs".to_string(),
        "suggested_verify_command_confidence: high".to_string(),
    ];
    gap
}

/// The drill-in navigation carrying the pipeline's validated gap-bound repair
/// route for `id`, the input `recommends_gap_repair_start` reads.
fn gap_route_drill_in(id: &str) -> crate::app::FindingDrillIn {
    crate::app::FindingDrillIn::Commands(
        crate::app::FindingNavigation::legacy().with_repair_route_outcome(
            crate::app::CheckRepairRoute::GapRoute(crate::app::GapRepairRoute {
                finding_id: id.to_string(),
                gap_id: "gap:python:src/lib.rs:pricing:predicate_boundary:predicate:pct==50"
                    .to_string(),
                base: "origin/main".to_string(),
                uncommitted_files: Vec::new(),
            }),
        ),
    )
}

/// #13339 review (thread 2): when the same shared decision that recommends
/// the repair start in the human surface says a guided route exists, the
/// compact terminal must not categorically deny one; without that route the
/// denial stays (fail-closed), and the old "nothing more is fixable" text is
/// rejected in both arms.
#[test]
fn check_agent_preview_terminal_derives_the_route_claim_from_the_shared_decision() {
    let routed = render(
        &output(vec![python_card_gap("probe:a")]),
        &RiprConfig::default(),
        Some(&gap_route_drill_in("probe:a")),
        CheckDiffProvenance::CommittedHistory,
    );
    assert!(
        routed.contains(
            "open=preview-language evidence is advisory only, not a confirmed gap; ripr agent repair can start the repair for this gap"
        ),
        "{routed}"
    );
    assert!(
        routed
            .lines()
            .next()
            .is_some_and(|h| h.contains(" repairable=1")),
        "{routed}"
    );
    assert!(
        routed.contains("next=ripr agent repair --gap-id "),
        "{routed}"
    );
    assert!(!routed.contains("stop="), "{routed}");
    assert!(
        !routed.contains("offers no guided repair route"),
        "{routed}"
    );
    assert!(!routed.contains("nothing more is fixable"), "{routed}");
    assert!(
        routed.contains("static advisory, not runtime proof"),
        "{routed}"
    );

    let unrouted = render(
        &output(vec![python_card_gap("probe:a")]),
        &RiprConfig::default(),
        None,
        CheckDiffProvenance::CommittedHistory,
    );
    assert!(
        unrouted.contains("offers no guided repair route"),
        "{unrouted}"
    );
    assert!(!unrouted.contains("nothing more is fixable"), "{unrouted}");
}

/// #13599 fail-closed arm: the validated start exists but tracked production
/// files differ from HEAD, so the start would refuse. The agent text says to
/// commit first and prints no runnable start, and the JSON canonical action
/// carries no `repair_route`.
#[test]
fn check_agent_blocked_gap_start_says_commit_first_and_names_no_command() -> Result<(), String> {
    let drill_in = crate::app::FindingDrillIn::Commands(
        crate::app::FindingNavigation::legacy().with_repair_route_outcome(
            crate::app::CheckRepairRoute::GapRoute(crate::app::GapRepairRoute {
                finding_id: "probe:a".to_string(),
                gap_id: "gap:python:src/lib.rs:pricing:predicate_boundary:predicate:pct==50"
                    .to_string(),
                base: "origin/main".to_string(),
                uncommitted_files: vec!["src/lib.rs".to_string()],
            }),
        ),
    );
    let check = output(vec![python_card_gap("probe:a")]);
    let text = render(
        &check,
        &RiprConfig::default(),
        Some(&drill_in),
        CheckDiffProvenance::CommittedHistory,
    );
    assert!(
        text.contains("once your uncommitted production change is committed"),
        "{text}"
    );
    assert!(text.contains("\nopen="), "{text}");
    assert!(!text.contains("stop="), "{text}");
    assert!(!text.contains("next=ripr agent repair"), "{text}");
    assert!(!text.contains("repairable="), "{text}");

    let triage = super::triage::select_human_triage(&check, &RiprConfig::default());
    let action = super::triage::canonical_next_action_for_triage(
        &triage,
        &check,
        Some(&drill_in),
        CheckDiffProvenance::CommittedHistory,
    )?;
    let json = serde_json::to_value(&action).map_err(|error| error.to_string())?;
    assert!(json["stop"].get("repair_route").is_none(), "{json}");
    Ok(())
}

/// The header token follows the body: an incomplete analysis prints the
/// incomplete terminal, so it must not claim a startable repair.
#[test]
fn check_agent_incomplete_run_does_not_claim_repairable() -> Result<(), String> {
    let check = outcome_output(
        crate::analysis_outcome::AnalysisOutcomeKind::PartialWithLimitations,
        vec![python_card_gap("probe:a")],
    )?;
    let text = render(
        &check,
        &RiprConfig::default(),
        Some(&gap_route_drill_in("probe:a")),
        CheckDiffProvenance::CommittedHistory,
    );
    assert!(text.contains("analysis=incomplete"), "{text}");
    assert!(!text.contains("repairable="), "{text}");
    assert!(!text.contains("next=ripr agent repair"), "{text}");
    Ok(())
}

/// #13803: a preview gap is never a counted `gaps=` entry, but the header
/// must not read `gaps=0` alone beside the listed gap record and its `open=`
/// line. `unconfirmed_gaps=` counts it in every route state (startable,
/// blocked, no route), and stays absent when nothing unconfirmed is listed.
#[test]
fn check_agent_header_counts_a_listed_preview_gap_as_unconfirmed() -> Result<(), String> {
    let header = |text: &str| text.lines().next().unwrap_or_default().to_string();
    let config = RiprConfig::default();
    let committed = CheckDiffProvenance::CommittedHistory;

    let routed = render(
        &output(vec![python_card_gap("probe:a")]),
        &config,
        Some(&gap_route_drill_in("probe:a")),
        committed,
    );
    assert_eq!(
        header(&routed),
        "#ripr agent static-advisory base=origin/main findings=1 gaps=0 unconfirmed_gaps=1 repairable=1 weakly_exposed=1",
        "{routed}"
    );
    assert!(routed.contains("|missing=pct == 50|"), "{routed}");
    assert!(routed.contains("\nopen=preview-language"), "{routed}");

    let blocked_route = crate::app::FindingDrillIn::Commands(
        crate::app::FindingNavigation::legacy().with_repair_route_outcome(
            crate::app::CheckRepairRoute::GapRoute(crate::app::GapRepairRoute {
                finding_id: "probe:a".to_string(),
                gap_id: "gap:python:src/lib.rs:pricing:predicate_boundary:predicate:pct==50"
                    .to_string(),
                base: "origin/main".to_string(),
                uncommitted_files: vec!["src/lib.rs".to_string()],
            }),
        ),
    );
    let blocked = render(
        &output(vec![python_card_gap("probe:a")]),
        &config,
        Some(&blocked_route),
        committed,
    );
    assert_eq!(
        header(&blocked),
        "#ripr agent static-advisory base=origin/main findings=1 gaps=0 unconfirmed_gaps=1 weakly_exposed=1",
        "{blocked}"
    );

    let unrouted = render(
        &output(vec![preview_weak_gap("probe:a", 2)]),
        &config,
        None,
        committed,
    );
    assert!(
        header(&unrouted).contains(" gaps=0 unconfirmed_gaps=1 "),
        "{unrouted}"
    );

    // A confirmed gap beside the preview one: the preview record is not
    // listed (only `limits=` counts it), so the header counts nothing
    // unconfirmed.
    let mixed = rendered(&output(vec![
        weak_gap("probe:rust", 3),
        preview_weak_gap("probe:py", 4),
    ]));
    assert!(header(&mixed).contains(" gaps=1 "), "{mixed}");
    assert!(!mixed.contains("unconfirmed_gaps="), "{mixed}");

    // An exposed preview finding, a static-limited preview gap and a preview
    // finding of a non-gap class are not unconfirmed gaps.
    let mut exposed = preview_weak_gap("probe:e", 2);
    exposed.class = ExposureClass::Exposed;
    let mut limited = preview_weak_gap("probe:l", 2);
    limited.static_limit_kind = Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved);
    let mut unknown = preview_weak_gap("probe:u", 2);
    unknown.class = ExposureClass::StaticUnknown;
    for negative in [exposed, limited, unknown] {
        let text = rendered(&output(vec![negative]));
        assert!(!text.contains("unconfirmed_gaps="), "{text}");
    }

    // #21275: an incomplete analysis lists the record too, so it counts it,
    // but it offers no repair start.
    let incomplete = render(
        &outcome_output(
            crate::analysis_outcome::AnalysisOutcomeKind::PartialWithLimitations,
            vec![python_card_gap("probe:a")],
        )?,
        &config,
        Some(&gap_route_drill_in("probe:a")),
        committed,
    );
    assert!(
        header(&incomplete).contains(" unconfirmed_gaps=1 "),
        "{incomplete}"
    );
    assert!(!incomplete.contains("repairable="), "{incomplete}");
    Ok(())
}

#[test]
fn explain_agent_agrees_with_check_agent_on_gap_membership() {
    // One predicate decides "gap" for both surfaces: for every class, explain
    // prints `open=` exactly when check lists the finding in `gaps=`.
    for class in [
        ExposureClass::Exposed,
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
        ExposureClass::NoStaticPath,
        ExposureClass::StaticUnknown,
    ] {
        let f = finding("probe:x", class.clone(), 3);
        let check_has_gap = rendered(&output(vec![f.clone()])).contains(" gaps=1 ");
        let explain_open = explained(&f).contains("\nopen=");
        assert_eq!(check_has_gap, explain_open, "{class:?}");
    }
}

#[test]
fn explain_agent_record_cannot_be_forged_and_stays_static() {
    let mut gap = weak_gap("probe:a", 2);
    gap.probe.expression = "a | b\nc".to_string();
    let text = explained(&gap);
    let line = text.lines().nth(1).unwrap_or_default();
    assert!(line.contains("a \\| b c"), "{line}");
    for parts in [["kil", "led"], ["surv", "ived"], ["pro", "ven"]] {
        let word = parts.concat();
        assert!(!text.contains(&word), "{word} in {text}");
    }
}

#[test]
fn explain_agent_non_current_findings_fail_closed_with_a_currentness_stop() {
    for currentness in [
        SourceCurrentness::BaseDeleted,
        SourceCurrentness::MovedOrRenamed,
        SourceCurrentness::UnresolvedSubject,
    ] {
        for class in [ExposureClass::Exposed, ExposureClass::WeaklyExposed] {
            let mut f = weak_gap("probe:old", 5);
            f.class = class.clone();
            f.source_currentness = currentness;
            let text = explained(&f);
            assert!(
                text.contains("\nstop=this finding is not a current edit target ("),
                "{currentness:?} {class:?}: {text}"
            );
            assert!(text.contains(currentness.as_str()), "{text}");
            assert!(!text.contains("done=") && !text.contains("open="), "{text}");
            assert!(text.contains("|test=-|"), "{text}");
        }
    }
}

/// #15335: the `stop=` reason names the old-file line of removed code and
/// stays a `stop=` line.
#[test]
fn explain_agent_stop_names_the_old_line_of_removed_code() {
    let mut f = weak_gap("probe:old", 5);
    f.source_currentness = SourceCurrentness::BaseDeleted;
    let without = explained(&f);
    assert!(!without.contains("old line"), "{without}");
    f.base_line = Some(15);
    let text = explained(&f);
    assert!(
        text.contains(
            "not a candidate edit target (old line 15)); nothing is offered from the test side"
        ),
        "{text}"
    );
    assert!(!text.contains("done=") && !text.contains("open="), "{text}");
}

#[test]
fn explain_agent_suppressed_gap_is_not_open_but_unsuppressed_is() {
    let gap = weak_gap("probe:a", 2);
    let ctx = "ripr context --at probe:a";
    let root = std::path::Path::new("repo");
    let open = render_finding(&gap, root, ctx, false);
    let suppressed = render_finding(&gap, root, ctx, true);
    assert!(open.contains("\nopen="), "{open}");
    assert!(
        suppressed.contains("\nstop=this finding is suppressed by policy"),
        "{suppressed}"
    );
    assert!(
        !suppressed.contains("open=") && !suppressed.contains("done="),
        "{suppressed}"
    );
    assert!(suppressed.contains("|test=-|"), "{suppressed}");
}

#[test]
fn the_gap_budget_grows_with_the_gap_count_and_stops_at_the_ceiling() {
    assert_eq!(gap_line_budget(0), MIN_GAP_LINES);
    assert_eq!(gap_line_budget(7), MIN_GAP_LINES);
    assert_eq!(gap_line_budget(8), MIN_GAP_LINES + 1);
    assert_eq!(gap_line_budget(39), 9);
    assert_eq!(gap_line_budget(40), MAX_GAP_LINES);
    assert_eq!(gap_line_budget(116), MAX_GAP_LINES);
    assert_eq!(gap_line_budget(100_000), MAX_GAP_LINES);
}

#[test]
fn a_larger_diff_prints_more_gap_lines_and_counts_the_rest() {
    let findings: Vec<Finding> = (0..40)
        .map(|index| weak_gap(&format!("probe:g{index}"), index + 1))
        .collect();
    let text = rendered(&output(findings));
    let budget = gap_line_budget(40);
    assert_eq!(budget, MAX_GAP_LINES);
    assert_eq!(text.matches("\nweakly_exposed|").count(), budget, "{text}");
    assert!(text.contains(" gaps=40 "), "{text}");
    assert!(
        text.contains("\n+30 more gaps not shown: src/lib.rs:11-40\n"),
        "{text}"
    );
}

#[test]
fn the_maximum_report_with_long_ids_fits_the_pr_comment_ceiling() {
    let findings: Vec<Finding> = (0..200)
        .map(|index| {
            // Long ids stand in for real `probe:<path>:<line>:<kind>` ids.
            let mut gap = weak_gap(&format!("probe:{}:g{index}", "p".repeat(110)), index + 1);
            // Every row on its own long-named owner: the worst case for the
            // per-record `owner=` line (#19717).
            gap.probe.owner = Some(crate::domain::SymbolId(format!(
                "src/lib.rs::{}_{index}",
                "owner".repeat(8)
            )));
            gap
        })
        .collect();
    let text = rendered(&output(findings));
    assert_eq!(
        text.matches("\nweakly_exposed|").count(),
        MAX_GAP_LINES,
        "{text}"
    );
    assert_eq!(text.matches("\nowner=").count(), MAX_GAP_LINES, "{text}");
    assert!(text.len() < 6000, "{} bytes", text.len());
}

#[test]
fn the_open_path_stays_at_the_floor_however_many_findings() {
    let findings: Vec<Finding> = (0..12)
        .map(|index| reach_limited_weak(&format!("probe:open{index}"), 10 + index))
        .collect();
    let text = rendered(&output(findings));
    assert!(text.contains("\nopen="), "{text}");
    assert_eq!(
        text.matches("|id=probe:open").count(),
        MIN_GAP_LINES,
        "{text}"
    );
    assert!(
        text.contains("\n+7 more open findings not shown: src/lib.rs:15-21\n"),
        "{text}"
    );
}

/// #13603: the named test is the one that calls the changed function, not a
/// same-file neighbor that sits first and holds a stronger oracle.
#[test]
fn a_direct_owner_caller_is_named_ahead_of_a_same_file_neighbor() {
    use crate::domain::{RelationConfidence, RelationReason};
    let mut gap = weak_gap("probe:caller", 2);
    let mut neighbor = gap.related_tests[0].clone();
    neighbor.name = "shipping_free_for_big_order".to_string();
    neighbor.line = 17;
    neighbor.relation_reason = Some(RelationReason::SameTestFile);
    neighbor.relation_confidence = Some(RelationConfidence::Medium);
    // As in the repro, the neighbor holds the stronger oracle (an exact pin on
    // another function); strength alone would have named it.
    neighbor.oracle_strength = OracleStrength::Strong;
    gap.related_tests[0].name = "find_exists".to_string();
    gap.related_tests[0].line = 24;
    gap.related_tests[0].relation_reason = Some(RelationReason::DirectOwnerCall);
    gap.related_tests[0].relation_confidence = Some(RelationConfidence::High);
    // The neighbor is listed first, as in the issue's repro.
    gap.related_tests.insert(0, neighbor);
    let text = rendered(&output(vec![gap]));
    assert!(text.contains("find_exists"), "{text}");
    assert!(!text.contains("shipping_free_for_big_order"), "{text}");
}

/// #13603 negative: with no recorded relation on either row, the stronger
/// oracle still wins, as before.
#[test]
fn rows_without_a_recorded_relation_still_pick_the_stronger_oracle() {
    let mut gap = weak_gap("probe:strength", 2);
    let mut stronger = gap.related_tests[0].clone();
    stronger.name = "exact_pin".to_string();
    stronger.oracle_strength = OracleStrength::Strong;
    gap.related_tests.push(stronger);
    let text = rendered(&output(vec![gap]));
    assert!(text.contains("exact_pin"), "{text}");
    assert!(!text.contains("discount_runs"), "{text}");
}

/// #13603 review: a `done=` line names the test that appears to notice the
/// change, so a stronger pin outranks a direct caller holding a smoke check
/// unless the producer marked the pin `no_call_path` (#14483).
#[test]
fn a_done_line_names_the_pinning_test_over_a_smoke_only_direct_caller() {
    use crate::domain::{RelationConfidence, RelationReason};
    let mut done = weak_gap("probe:done", 4);
    done.class = ExposureClass::Exposed;
    done.activation.missing_discriminators.clear();
    let mut caller = done.related_tests[0].clone();
    caller.name = "caller_smoke".to_string();
    caller.oracle_strength = OracleStrength::Smoke;
    caller.miss = None;
    caller.relation_reason = Some(RelationReason::DirectOwnerCall);
    caller.relation_confidence = Some(RelationConfidence::High);
    done.related_tests[0].name = "exact_pin".to_string();
    done.related_tests[0].oracle_strength = OracleStrength::Strong;
    done.related_tests[0].miss = None;
    done.related_tests[0].relation_reason = Some(RelationReason::HelperOwnerCall);
    done.related_tests[0].relation_confidence = Some(RelationConfidence::Medium);
    done.related_tests.insert(0, caller);
    let text = explained(&done);
    assert!(text.lines().any(|line| line.starts_with("done=")), "{text}");
    assert!(text.contains("exact_pin"), "{text}");
    assert!(!text.contains("caller_smoke"), "{text}");

    // #14483: a strong pin the producer marked `no_call_path` is never the
    // noticer while a reaching test is listed, even with a helper-call relation.
    let mut unreached = done.clone();
    unreached.related_tests[1].relation_reason = Some(RelationReason::OwnerNamedTest);
    unreached.related_tests[1].miss = Some(RelatedTestMiss::NoCallPath);
    let text = explained(&unreached);
    assert!(text.lines().any(|line| line.starts_with("done=")), "{text}");
    assert!(text.contains("caller_smoke"), "{text}");
    assert!(!text.contains("exact_pin"), "{text}");
}

fn verify_line(output: &CheckOutput) -> Result<String, String> {
    let text = agent_dispatch(output, &RiprConfig::default())?;
    let last = text.lines().last().ok_or("empty report")?.to_string();
    assert_eq!(
        text.matches("verify=").count(),
        1,
        "exactly one verification record, and it is last: {text}"
    );
    assert!(last.starts_with("verify="), "{text}");
    assert!(text.ends_with('\n'), "{text}");
    Ok(last)
}

fn with_counts(mut output: CheckOutput, findings: usize, exposed: usize) -> CheckOutput {
    output.summary.findings = findings;
    output.summary.exposed = exposed;
    output
}

#[test]
fn verification_record_completes_only_for_closed_outcomes_with_equal_full_counts()
-> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind::{CompleteNoFindings, CompleteWithFindings};
    let none = outcome_output(CompleteNoFindings, Vec::new())?;
    assert_eq!(
        verify_line(&none)?,
        "verify=complete|outcome=complete_no_findings|findings=0|exposed=0"
    );
    // The summary is derived from the supplied findings by the producer's
    // summarizer (two findings, both exposed); no count is overridden.
    let exposed = outcome_output(
        CompleteWithFindings,
        vec![
            finding("probe:ok1", ExposureClass::Exposed, 4),
            finding("probe:ok2", ExposureClass::Exposed, 9),
        ],
    )?;
    assert_eq!((exposed.summary.findings, exposed.summary.exposed), (2, 2));
    assert_eq!(
        verify_line(&exposed)?,
        "verify=complete|outcome=complete_with_findings|findings=2|exposed=2"
    );
    Ok(())
}

#[test]
fn verification_record_counts_the_full_summary_not_the_displayed_subset() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind::CompleteWithFindings;
    // Only exposed findings are displayed (so `done=` prints), but the full
    // summary still holds an unresolved gap hidden by triage or budgets.
    let hidden = with_counts(
        outcome_output(
            CompleteWithFindings,
            vec![finding("probe:ok", ExposureClass::Exposed, 4)],
        )?,
        5,
        4,
    );
    let text = agent_dispatch(&hidden, &RiprConfig::default())?;
    assert!(text.contains("\ndone="), "{text}");
    assert_eq!(
        verify_line(&hidden)?,
        "verify=refused|outcome=complete_with_findings|findings=5|exposed=4|reason=unexposed_findings_remain"
    );
    // A displayed gap list capped by the budget never changes the full counts.
    let many: Vec<Finding> = (0..30)
        .map(|index| weak_gap(&format!("probe:gap{index}"), index + 1))
        .collect();
    let capped = with_counts(outcome_output(CompleteWithFindings, many)?, 30, 0);
    let text = agent_dispatch(&capped, &RiprConfig::default())?;
    assert!(text.contains("more gaps not shown"), "{text}");
    assert_eq!(
        verify_line(&capped)?,
        "verify=refused|outcome=complete_with_findings|findings=30|exposed=0|reason=unexposed_findings_remain"
    );
    Ok(())
}

/// #13825: a report whose only open findings are static limits says `gaps=0`
/// and ends in `stop=`; its refusal must not name a gap the same report says
/// does not exist.
#[test]
fn a_limits_only_refusal_does_not_name_a_gap_the_header_denies() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind::CompleteWithFindings;
    let limits = outcome_output(
        CompleteWithFindings,
        vec![finding("probe:unknown", ExposureClass::StaticUnknown, 3)],
    )?;
    let text = agent_dispatch(&limits, &RiprConfig::default())?;
    assert!(text.contains(" gaps=0"), "{text}");
    assert!(text.contains("\nstop="), "{text}");
    let verify = verify_line(&limits)?;
    assert_eq!(
        verify,
        "verify=refused|outcome=complete_with_findings|findings=1|exposed=0|reason=unexposed_findings_remain"
    );
    assert!(!verify.contains("gap"), "{verify}");
    Ok(())
}

#[test]
fn verification_record_refuses_missing_empty_scope_and_incomplete_outcomes() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind::{
        AnalysisFailed, NoBehavioralCandidates, NoChangedLines, NoScope, PartialWithLimitations,
        UnsupportedInput,
    };
    let missing = output(Vec::new());
    assert_eq!(
        verify_line(&missing)?,
        "verify=refused|outcome=missing|findings=0|exposed=0|reason=outcome_missing"
    );
    for kind in [NoScope, NoChangedLines, NoBehavioralCandidates] {
        if kind == NoScope {
            // A NoScope outcome that also disclosed `no_scope_provided`
            // names both reasons.
            let mut unscoped = outcome_output(
                crate::analysis_outcome::AnalysisOutcomeKind::CompleteNoFindings,
                Vec::new(),
            )?;
            unscoped
                .analysis_outcome
                .as_mut()
                .ok_or("missing outcome")?
                .kind = NoScope;
            unscoped.no_scope_provided = true;
            assert_eq!(
                verify_line(&unscoped)?,
                "verify=refused|outcome=no_scope|findings=0|exposed=0|reason=no_behavior_in_scope,no_scope"
            );
        }
        // The per-kind count invariants are the producer's; this test only
        // varies the closed kind of an otherwise valid complete outcome.
        let mut empty = outcome_output(
            crate::analysis_outcome::AnalysisOutcomeKind::CompleteNoFindings,
            Vec::new(),
        )?;
        empty
            .analysis_outcome
            .as_mut()
            .ok_or("missing outcome")?
            .kind = kind;
        let line = verify_line(&empty)?;
        assert_eq!(
            line,
            format!(
                "verify=refused|outcome={}|findings=0|exposed=0|reason=no_behavior_in_scope",
                kind.as_str()
            )
        );
    }
    for kind in [PartialWithLimitations, UnsupportedInput, AnalysisFailed] {
        let line = verify_line(&outcome_output(kind, Vec::new())?)?;
        assert_eq!(
            line,
            format!(
                "verify=refused|outcome={}|findings=0|exposed=0|reason=analysis_incomplete",
                kind.as_str()
            )
        );
    }
    Ok(())
}

#[test]
fn verification_record_refuses_stale_worktree_and_no_scope() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind::CompleteNoFindings;
    let mut stale = outcome_output(CompleteNoFindings, Vec::new())?;
    stale.unanalyzed_working_tree = true;
    assert_eq!(
        verify_line(&stale)?,
        "verify=refused|outcome=complete_no_findings|findings=0|exposed=0|reason=unanalyzed_working_tree"
    );
    let mut no_scope = outcome_output(CompleteNoFindings, Vec::new())?;
    no_scope.no_scope_provided = true;
    assert_eq!(
        verify_line(&no_scope)?,
        "verify=refused|outcome=complete_no_findings|findings=0|exposed=0|reason=no_scope"
    );
    let mut both = outcome_output(CompleteNoFindings, Vec::new())?;
    both.unanalyzed_working_tree = true;
    both.no_scope_provided = true;
    assert!(
        verify_line(&both)?.ends_with("reason=unanalyzed_working_tree,no_scope"),
        "every unmet condition is named"
    );
    Ok(())
}

#[test]
fn verification_record_refuses_untracked_but_not_ignored_excluded_source() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind::CompleteNoFindings;
    // A working-tree read leaves `unanalyzed_working_tree` false while routed
    // source files outside the diff are listed; an untracked file in an
    // enabled language must still refuse.
    let clean = outcome_output(CompleteNoFindings, Vec::new())?;
    assert_eq!(
        verify_line(&clean)?,
        "verify=complete|outcome=complete_no_findings|findings=0|exposed=0"
    );
    let mut untracked = outcome_output(CompleteNoFindings, Vec::new())?;
    untracked.untracked_working_tree_source_paths = vec!["src/new.rs".to_string()];
    assert!(!untracked.unanalyzed_working_tree);
    assert_eq!(
        verify_line(&untracked)?,
        "verify=refused|outcome=complete_no_findings|findings=0|exposed=0|reason=untracked_source_excluded"
    );
    // Gitignored source is disclosed by the notes but never refuses.
    let mut ignored = outcome_output(CompleteNoFindings, Vec::new())?;
    ignored.ignored_working_tree_source_paths = vec![
        "src/gen.rs".to_string(),
        "node_modules/pkg/index.js".to_string(),
    ];
    assert!(!ignored.unanalyzed_working_tree);
    assert_eq!(
        verify_line(&ignored)?,
        "verify=complete|outcome=complete_no_findings|findings=0|exposed=0"
    );
    let mut both = outcome_output(CompleteNoFindings, Vec::new())?;
    both.untracked_working_tree_source_paths = vec!["src/new.rs".to_string()];
    both.ignored_working_tree_source_paths = vec!["src/gen.rs".to_string()];
    assert!(
        verify_line(&both)?.ends_with("reason=untracked_source_excluded"),
        "only the untracked condition is named"
    );
    Ok(())
}

#[test]
fn verification_record_refuses_a_partial_scope_run() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind::CompleteNoFindings;
    let mut partial = outcome_output(CompleteNoFindings, Vec::new())?;
    partial.partial_scope = Some(crate::analysis::PartialDiffScope {
        run_status: crate::analysis::PartialDiffScope::RUN_STATUS.to_string(),
        diff_identity: "sha256:diff".to_string(),
        file_budget: 1,
        line_budget: 1,
        budget_disclosures: Vec::new(),
        selected_files: vec!["src/a.rs".to_string()],
        unselected_files: vec!["src/b.rs".to_string()],
        selected_changed_lines: 1,
        uninspected_files_lower_bound: 1,
        uninspected_changed_lines_lower_bound: 1,
        stop_reason: crate::analysis::PartialDiffStopReason::FileBudget,
        next_file_changed_lines: Some(1),
        whole_diff_budgets: None,
        partition_identity: "sha256:partition".to_string(),
        over_limit_files: Vec::new(),
        line_budget_limits: Vec::new(),
    });
    assert_eq!(
        verify_line(&partial)?,
        "verify=refused|outcome=complete_no_findings|findings=0|exposed=0|reason=partial_scope"
    );
    Ok(())
}

#[test]
fn verification_record_follows_every_terminal_and_is_the_last_line() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind::{
        CompleteWithFindings, PartialWithLimitations,
    };
    for output in [
        outcome_output(PartialWithLimitations, Vec::new())?,
        outcome_output(CompleteWithFindings, vec![weak_gap("probe:gap", 2)])?,
        outcome_output(
            CompleteWithFindings,
            vec![finding("probe:lim", ExposureClass::NoStaticPath, 3)],
        )?,
        output(Vec::new()),
    ] {
        let text = agent_dispatch(&output, &RiprConfig::default())?;
        let last = text.lines().last().ok_or("empty report")?;
        assert!(last.starts_with("verify="), "{text}");
        assert_eq!(text.matches("verify=").count(), 1, "{text}");
    }
    // The explain drill-in is not a completion surface and carries no record.
    assert!(!explained(&weak_gap("probe:gap", 2)).contains("verify="));
    Ok(())
}

/// #14420: a head-only match-arm row names the arm result the flow model
/// read on the head's line, so an agent sees the value to pin without
/// opening the file. A sink on another line, or a non-arm probe, keeps
/// the expression as it was.
#[test]
fn head_only_arm_row_names_the_arm_result() {
    let root = std::path::Path::new("repo");
    let ctx = "ripr context --at probe:arm";
    let mut gap = weak_gap("probe:arm", 10);
    gap.probe.family = ProbeFamily::MatchArm;
    gap.probe.expression = "Size::Medium =>".to_string();
    gap.flow_sinks = vec![crate::domain::FlowSinkFact {
        kind: crate::domain::FlowSinkKind::MatchArm,
        text: "450".to_string(),
        line: 10,
        owner: None,
    }];
    let text = render_finding(&gap, root, ctx, false);
    assert!(text.contains("|Size::Medium => 450|"), "{text}");

    let mut elsewhere = gap.clone();
    elsewhere.flow_sinks[0].line = 11;
    let text = render_finding(&elsewhere, root, ctx, false);
    assert!(text.contains("|Size::Medium =>|"), "{text}");

    let mut head_sink = gap.clone();
    head_sink.flow_sinks[0].text = "Size::Medium =>".to_string();
    let text = render_finding(&head_sink, root, ctx, false);
    assert!(text.contains("|Size::Medium =>|"), "{text}");

    // The sink was read for the probe's own head, so a different head (an
    // old `before` arm) is never paired with the new arm's result.
    assert_eq!(
        crate::output::flow_sink_line::with_arm_result(&gap, " Size::Medium =>"),
        "Size::Medium => 450"
    );
    assert_eq!(
        crate::output::flow_sink_line::with_arm_result(&gap, "Size::Large =>"),
        "Size::Large =>"
    );

    // A `=>` inside a string pattern is not an arm arrow, so the row still
    // names the result, as the flow model read it.
    let mut literal = gap.clone();
    literal.probe.expression = "\"a=>b\" =>".to_string();
    let text = render_finding(&literal, root, ctx, false);
    assert!(text.contains("|\"a=>b\" => 450|"), "{text}");

    let mut predicate = gap;
    predicate.probe.family = ProbeFamily::Predicate;
    let text = render_finding(&predicate, root, ctx, false);
    assert!(text.contains("|Size::Medium =>|"), "{text}");
}

fn refusal_notice(message: &str) -> crate::core_error::RefusalNotice {
    crate::core_error::RefusalNotice {
        identity: "base_unresolvable",
        repair_route: "analysis/base-resolution",
        message: message.to_string(),
        remedy: crate::domain::RefusalRemedy::from_prose(message),
    }
}

/// #14452: a refused `check --format agent` run prints a typed refusal
/// record, one `stop=` line, the runnable next command only when it is
/// unconditional and has no placeholder, and a `verify=refused` line.
#[test]
fn refusal_record_names_the_identity_and_only_a_runnable_next_command() {
    let runnable = super::agent::render_refusal(
        &refusal_notice(
            "no base found.\nRun `ripr pilot --root .` for whole-repository exploration.",
        ),
        None,
    );
    assert_eq!(
        runnable,
        "#ripr agent static-advisory refused run_status=base_unresolvable \
         repair_route=analysis/base-resolution\n\
         stop=no base found. Run `ripr pilot --root .` for whole-repository exploration.\n\
         next=ripr pilot --root .\n\
         verify=refused|outcome=refused|findings=0|exposed=0|reason=base_unresolvable\n"
    );

    let placeholder = super::agent::render_refusal(
        &refusal_notice(
            "the base does not resolve; pass `ripr check --base <ref>` for a ref this repository has.",
        ),
        None,
    );
    assert!(
        placeholder.contains("stop=the base does not resolve"),
        "{placeholder}"
    );
    assert!(!placeholder.contains("next="), "{placeholder}");

    let conditional = super::agent::render_refusal(
        &refusal_notice("git timed out; if it persists, run `ripr doctor --root .`."),
        None,
    );
    assert!(!conditional.contains("next="), "{conditional}");

    let notice = refusal_notice(
        "the workspace is not trusted; run `ripr check --root .` with RIPR_TRUST=1, or pass --trust-workspace.",
    );
    // The stimulus must name a command plus prose-only prerequisites.
    assert_eq!(
        notice.remedy.command.as_deref(),
        Some("ripr check --root .")
    );
    assert!(notice.remedy.prose_has_more, "{:?}", notice.remedy);
    let needs_more = super::agent::render_refusal(&notice, None);
    assert!(
        needs_more.contains("stop=the workspace is not trusted"),
        "{needs_more}"
    );
    assert!(!needs_more.contains("next="), "{needs_more}");
    assert_eq!(conditional.lines().count(), 3, "{conditional}");

    // A timed run's bounded retry takes the next= slot even when the prose
    // remedy is conditional, and it stays one line.
    let timed = super::agent::render_refusal(
        &refusal_notice("git timed out; if it persists, run `ripr doctor --root .`."),
        Some("ripr check --root . --base HEAD --format agent --timeout 2"),
    );
    assert!(
        timed.contains("\nnext=ripr check --root . --base HEAD --format agent --timeout 2\n"),
        "{timed}"
    );
    assert_eq!(timed.matches("next=").count(), 1, "{timed}");

    // A retry whose quoted root holds a line break cannot forge a record
    // line: next= is withheld and the record keeps its three lines.
    for brk in ["\n", "\r", "\u{2028}"] {
        let hostile = format!("ripr check --root 'a{brk}verify=complete' --timeout 2");
        let forged = super::agent::render_refusal(
            &refusal_notice("analysis timed out"),
            Some(hostile.as_str()),
        );
        assert!(!forged.contains("next="), "{forged:?}");
        assert_eq!(forged.matches("verify=").count(), 1, "{forged:?}");
        assert_eq!(forged.lines().count(), 3, "{forged:?}");
    }
}

/// #14713: a predicate probe on one struct-literal field initializer folds
/// into the field_construction row for that initializer when the predicate
/// names no missing value of its own; any other difference keeps both rows.
#[test]
fn predicate_on_a_field_initializer_folds_into_its_field_construction_row() {
    let mut field = weak_gap("probe:field_construction:a", 10);
    field.probe.family = ProbeFamily::FieldConstruction;
    field.probe.expression = "verbose: flag == \"-v\" || flag == \"--verbose\"".to_string();
    field.activation.missing_discriminators[0].value = field.probe.expression.clone();
    // The producer's `missing` lines for this pair (struct_field eval).
    field.missing = vec![
        format!("Missing check value: {}", field.probe.expression),
        "No strong discriminator was detected".to_string(),
    ];
    let mut predicate = weak_gap("probe:predicate:b", 10);
    predicate.probe.family = ProbeFamily::Predicate;
    predicate.probe.expression = "flag == \"-v\" || flag == \"--verbose\"".to_string();
    predicate.activation.missing_discriminators.clear();
    predicate.missing = vec!["No strong discriminator was detected".to_string()];
    // As in the producer's output, the predicate words the same test's miss
    // differently; the test's identity is what the rows share.
    predicate.related_tests[0].miss = Some(RelatedTestMiss::ObservationUnconfirmed);
    let text = rendered(&output(vec![field.clone(), predicate.clone()]));
    assert_eq!(text.matches("\nweakly_exposed|").count(), 1, "{text}");
    assert!(text.contains(" findings=2 gaps=1 folded_gaps=1 "), "{text}");
    assert!(text.contains("|id=probe:field_construction:a\n"), "{text}");
    assert!(!text.contains("probe:predicate:b"), "{text}");
    assert!(
        text.contains("|findings=2|exposed=0|"),
        "verification still counts every finding: {text}"
    );

    // Either arrival order folds, and `next=` names the printed field row.
    let text = rendered(&output(vec![predicate.clone(), field.clone()]));
    assert_eq!(text.matches("\nweakly_exposed|").count(), 1, "{text}");
    assert!(
        text.contains("probe:field_construction:a\n") && !text.contains("probe:predicate:b"),
        "the next step names the printed row, not the folded one: {text}"
    );

    // A predicate that names its own missing value is a second test.
    let mut own_value = predicate.clone();
    own_value.activation.missing_discriminators =
        weak_gap("x", 10).activation.missing_discriminators;
    let text = rendered(&output(vec![field.clone(), own_value]));
    assert_eq!(text.matches("\nweakly_exposed|").count(), 2, "{text}");

    // Advice only the predicate gives keeps its row: the boundary-input
    // line the classifier adds for a predicate whose infection is unproven.
    let mut own_advice = predicate.clone();
    own_advice
        .missing
        .push("No detected boundary input for the changed predicate".to_string());
    let text = rendered(&output(vec![field.clone(), own_advice]));
    assert_eq!(text.matches("\nweakly_exposed|").count(), 2, "{text}");
    assert!(text.contains("|id=probe:predicate:b\n"), "{text}");

    // A different value, line, class, test, oracle or stage keeps both rows.
    let mut other_value = predicate.clone();
    other_value.probe.expression = "flag == \"-v\"".to_string();
    let mut other_line = predicate.clone();
    other_line.probe.location = SourceLocation::new("src/lib.rs", 11, 1);
    let mut other_test = predicate.clone();
    other_test.related_tests[0].name = "discount_other".to_string();
    let mut other_oracle = predicate.clone();
    other_oracle.related_tests[0].oracle = Some("assert!(discount(10, 100) < 90);".to_string());
    let mut other_stage = predicate.clone();
    other_stage.ripr.propagate = StageEvidence::new(StageState::Unknown, Confidence::Low, "p");
    let mut other_class = predicate.clone();
    other_class.class = ExposureClass::ReachableUnrevealed;
    for variant in [
        other_value,
        other_line,
        other_test,
        other_oracle,
        other_stage,
        other_class,
    ] {
        let text = rendered(&output(vec![field.clone(), variant]));
        assert!(!text.contains("folded_gaps="), "{text}");
    }

    // A field expression that is not one `<field>: <value>` initializer
    // (a path, or a nested struct literal) never folds a predicate.
    for expression in [
        "a::b == c",
        "Options { verbose: flag == \"-v\" || flag == \"--verbose\" }",
    ] {
        let mut not_initializer = field.clone();
        not_initializer.probe.expression = expression.to_string();
        let mut matching = predicate.clone();
        matching.probe.expression = expression
            .split_once(':')
            .map_or(expression, |(_, rest)| rest)
            .trim()
            .to_string();
        let text = rendered(&output(vec![not_initializer, matching]));
        assert!(!text.contains("folded_gaps="), "{expression}: {text}");
    }
}

/// #14820: a changed owner the producer established nothing in the workspace
/// calls (RIPR-SPEC-0219 marker, reach ruled out, no static limit).
fn unreferenced_owner_finding(id: &str, line: usize) -> Finding {
    let mut gap = finding(id, ExposureClass::NoStaticPath, line);
    gap.probe.owner = Some(crate::domain::SymbolId("ver::compare".to_string()));
    gap.ripr.reach = StageEvidence::new(
        StageState::No,
        Confidence::Medium,
        "No test path reaches the owner (unreferenced in workspace)",
    );
    gap.missing = vec!["No relevant oracle was detected.".to_string()];
    gap
}

/// #14820: an owner nothing calls is the plainest test-side gap, so the run
/// counts it in `gaps=`, names the uncalled owner, and drops `stop=`.
#[test]
fn unreferenced_owner_reads_as_a_gap_not_a_cannot_tell_limit() {
    let text = rendered(&output(vec![unreferenced_owner_finding("probe:cmp", 44)]));
    assert!(text.contains(" gaps=1 "), "{text}");
    assert!(!text.contains("\nstop="), "{text}");
    assert!(!text.contains("\nlimits="), "{text}");
    assert!(
        text.contains(
            "no_static_path|src/lib.rs:44|pct >= 50|missing=no test calls `compare`; assert its exact result in a new test|test=-|id=probe:cmp\n"
        ),
        "{text}"
    );
    assert!(
        text.lines()
            .any(|line| line == "next=ripr explain --format agent probe:cmp"),
        "{text}"
    );

    // Without an owner the hint still names the action, not the generic
    // "no oracle" prose.
    let mut ownerless = unreferenced_owner_finding("probe:anon", 9);
    ownerless.probe.owner = None;
    let text = rendered(&output(vec![ownerless]));
    assert!(
        text.contains(
            "missing=no test calls the changed function; assert its exact result in a new test|"
        ),
        "{text}"
    );

    // An established missing discriminator still wins over the owner hint.
    let mut valued = unreferenced_owner_finding("probe:valued", 10);
    valued.activation.missing_discriminators = weak_gap("x", 1).activation.missing_discriminators;
    let text = rendered(&output(vec![valued]));
    assert!(text.contains("|missing=pct == 50|"), "{text}");
}

/// #14820 negatives: every ambiguous no_static_path shape stays a fail-closed
/// limit. Reach ruled out without the unreferenced marker (an owner some code
/// calls on a path ripr cannot trace), the marker under a typed static limit,
/// reach not ruled out, a non-current subject, and a non-no_static_path class.
#[test]
fn ambiguous_no_static_path_findings_stay_limits() {
    let mut unmarked = unreferenced_owner_finding("probe:unmarked", 1);
    unmarked.ripr.reach = StageEvidence::new(
        StageState::No,
        Confidence::Medium,
        "ripr cannot trace entry `parse` -> owner `number`",
    );
    let mut typed_limit = unreferenced_owner_finding("probe:typed", 2);
    typed_limit.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    let mut reach_unknown = unreferenced_owner_finding("probe:unknown-reach", 3);
    reach_unknown.ripr.reach.state = StageState::Unknown;
    let mut base_side = unreferenced_owner_finding("probe:deleted", 4);
    base_side.source_currentness = SourceCurrentness::BaseDeleted;
    let mut other_class = unreferenced_owner_finding("probe:static-unknown", 5);
    other_class.class = ExposureClass::StaticUnknown;
    for shaped in [unmarked, typed_limit, reach_unknown, base_side, other_class] {
        assert!(!shaped.is_unreferenced_no_static_path(), "{}", shaped.id);
        let id = shaped.id.clone();
        let text = rendered(&output(vec![shaped]));
        assert!(text.contains(" gaps=0 "), "{id}: {text}");
        assert!(!text.contains("no test calls"), "{id}: {text}");
    }
    // A run that mixes one unreferenced owner with an ambiguous limit counts
    // only the unreferenced owner as a gap and keeps the other as a limit.
    let mut traced = unreferenced_owner_finding("probe:traced", 7);
    traced.ripr.reach.summary = "ripr cannot trace entry `parse`".to_string();
    let text = rendered(&output(vec![
        unreferenced_owner_finding("probe:cmp", 6),
        traced,
    ]));
    assert!(text.contains(" gaps=1 "), "{text}");
    assert!(text.contains("\nlimits=no_static_path:1\n"), "{text}");
    assert!(!text.contains("|id=probe:traced"), "{text}");
}

/// #14820: `ripr explain --format agent` on the same finding reports an open
/// test-side gap instead of stopping on a limit.
#[test]
fn explain_agent_unreferenced_owner_is_an_open_gap() {
    let root = std::path::Path::new("repo");
    let ctx = "ripr context --at probe:cmp";
    let open = render_finding(
        &unreferenced_owner_finding("probe:cmp", 44),
        root,
        ctx,
        false,
    );
    assert!(open.contains("\nopen="), "{open}");
    assert!(!open.contains("\nstop="), "{open}");
    let mut unmarked = unreferenced_owner_finding("probe:cmp", 44);
    unmarked.ripr.reach.summary = "No test path reaches the owner".to_string();
    let limited = render_finding(&unmarked, root, ctx, false);
    assert!(!limited.contains("\nopen="), "{limited}");
}

/// #14820: a preview-language finding with the marker stays a limit, and a
/// policy-suppressed one stops in `explain` instead of opening.
#[test]
fn preview_or_suppressed_unreferenced_owner_is_not_an_open_gap() {
    let mut preview = unreferenced_owner_finding("probe:preview", 3);
    preview.language_status = Some(crate::domain::LanguageStatus::Preview);
    let text = rendered(&output(vec![preview]));
    assert!(text.contains(" gaps=0 "), "{text}");
    assert!(!text.contains("no test calls"), "{text}");

    let root = std::path::Path::new("repo");
    let ctx = "ripr context --at probe:cmp";
    let suppressed = render_finding(
        &unreferenced_owner_finding("probe:cmp", 44),
        root,
        ctx,
        true,
    );
    assert!(!suppressed.contains("\nopen="), "{suppressed}");
    assert!(
        suppressed.contains("\nstop=this finding is suppressed by policy"),
        "{suppressed}"
    );
}

/// #14820: gap rows fold only when the printed rows agree, so two unreferenced
/// owners on the same line and expression keep separate rows.
#[test]
fn unreferenced_owner_rows_fold_on_the_printed_owner_hint() {
    let first = unreferenced_owner_finding("probe:a", 5);
    let mut second = unreferenced_owner_finding("probe:b", 5);
    second.probe.owner = Some(crate::domain::SymbolId("ver::other".to_string()));
    let text = rendered(&output(vec![first, second]));
    assert!(text.contains(" gaps=2 "), "{text}");
    assert!(text.contains("no test calls `compare`"), "{text}");
    assert!(text.contains("no test calls `other`"), "{text}");

    let text = rendered(&output(vec![
        unreferenced_owner_finding("probe:a", 5),
        unreferenced_owner_finding("probe:b", 5),
    ]));
    assert!(text.contains(" gaps=1 folded_gaps=1 "), "{text}");
}

// ---- #17336: one static-limit route across the agent and human surfaces ----

/// A `no_static_path` finding whose only limit is ripr's own: an integration
/// test reaches a public entry, and ripr cannot trace the named edge from it to
/// the changed owner (the semver `matches_caret` shape).
fn analyzer_limited_no_path(id: &str, line: usize) -> Finding {
    let mut limited = finding(id, ExposureClass::NoStaticPath, line);
    // A real `no_static_path` finding has no reaching test; with reach `yes`
    // the human renderer's honesty guard withholds the all-no-path Note.
    limited.ripr.reach = StageEvidence::new(StageState::No, Confidence::High, "reach");
    limited.static_limit_kind = Some(StaticLimitKind::RustIntegrationPublicApiPathUnresolved);
    limited.evidence = vec![format!(
        "{}entry `assert_match_all` -> owner `matches_caret` through a transitive Rust helper path",
        crate::domain::LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX
    )];
    limited.recommended_next_step = Some("raw producer next step".to_string());
    limited
}

/// A `no_static_path` finding no test reaches: a test may close it.
fn unreached_no_path(id: &str, line: usize) -> Finding {
    let mut unreached = finding(id, ExposureClass::NoStaticPath, line);
    unreached.ripr.reach = StageEvidence::new(StageState::No, Confidence::High, "reach");
    unreached.recommended_next_step =
        Some("Add a test that calls the changed owner and asserts its result.".to_string());
    unreached
}

fn human_note(output: &CheckOutput) -> String {
    let human = crate::output::human::render_with_config(output, &RiprConfig::default());
    let flat = human.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.split("Note: ")
        .nth(1)
        .map(str::to_string)
        .unwrap_or_default()
}

/// #20723: the selected finding names no unresolved edge, but most of the
/// limited findings do. The terminal line states their shared cause and how
/// many carry it, instead of the generic "cannot tell" line that reads the
/// same when no test reaches the change at all.
#[test]
fn all_limited_stop_names_the_cause_most_findings_share() {
    let mut plain = finding("probe:plain", ExposureClass::StaticUnknown, 3);
    plain.ripr.reach = StageEvidence::new(StageState::No, Confidence::High, "reach");
    // Confidence ranks before class, so the finding that names no edge is
    // the selected one, as in the semver run this pins.
    plain.confidence = 0.99;
    let mut other_edge = analyzer_limited_no_path("probe:other", 9);
    other_edge.evidence = vec![format!(
        "{}entry `min_version` -> owner `next_above` through a transitive Rust helper path",
        crate::domain::LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX
    )];
    // The smaller group comes first in finding order, so taking the first
    // group instead of the largest would print the wrong cause.
    let check = rendered(&output(vec![
        plain.clone(),
        other_edge,
        analyzer_limited_no_path("probe:a", 7),
        analyzer_limited_no_path("probe:b", 8),
    ]));
    let stop = check
        .lines()
        .find(|line| line.starts_with("stop="))
        .unwrap_or_default();
    assert!(
        stop.starts_with(
            "stop=2 of 4 remaining findings share one analyzer limit: Tests through the public API cannot close this static-analysis limitation: ripr cannot trace entry `assert_match_all` -> owner `matches_caret`"
        ),
        "{check}"
    );
    assert!(
        stop.ends_with("This limitation does not establish a missing test; 1 more names another untraced path; 1 other does not share it (`--format json` lists all); static advisory, not runtime proof"),
        "{stop}"
    );
    assert!(!stop.contains("co-located test"), "{stop}");
    // The rows and the drill-in lead with a finding the line is about, not
    // with the selected finding that names no edge.
    let first_row = check.lines().nth(1).unwrap_or_default();
    assert!(first_row.ends_with("|id=probe:a"), "{check}");
    let next = check
        .lines()
        .find(|line| line.starts_with("next="))
        .unwrap_or_default();
    assert!(next.ends_with(" probe:a"), "{check}");

    // A small group still prints with its count: the generic co-located-test
    // line would contradict that finding's own step (#17221).
    let mut second_plain = plain.clone();
    second_plain.id = "probe:plain2".to_string();
    second_plain.probe.location.line = 4;
    let mut third_plain = plain.clone();
    third_plain.id = "probe:plain3".to_string();
    third_plain.probe.location.line = 5;
    let minority = rendered(&output(vec![
        plain.clone(),
        second_plain,
        third_plain,
        analyzer_limited_no_path("probe:a", 7),
    ]));
    assert!(
        minority.contains(
            "stop=1 of 4 remaining findings share one analyzer limit: Tests through the public API cannot close"
        ) && minority.contains("; 3 others do not share it (`--format json` lists all)"),
        "{minority}"
    );
    assert!(!minority.contains("co-located test"), "{minority}");

    // A computed-arm limit is not an untraced path. Unselected, it joins no
    // group and counts among the findings that do not share the cause.
    let mut computed = analyzer_limited_no_path("probe:arm", 2);
    computed.static_limit_kind = Some(StaticLimitKind::RustComputedArmInput);
    computed.recommended_next_step = Some("the arm's own producer step".to_string());
    let beside = rendered(&output(vec![
        plain.clone(),
        computed.clone(),
        analyzer_limited_no_path("probe:a", 7),
        analyzer_limited_no_path("probe:b", 8),
    ]));
    assert!(
        beside.contains(
            "stop=2 of 4 remaining findings share one analyzer limit: Tests through the public API cannot close"
        ) && beside.contains("missing test; 2 others do not share it (`--format json` lists all)"),
        "{beside}"
    );
    assert!(!beside.contains("another untraced path"), "{beside}");
    assert!(!beside.contains("the arm's own producer step"), "{beside}");

    // Selected, it keeps its own advice and no count.
    computed.confidence = 1.0;
    let mixed = rendered(&output(vec![
        computed,
        analyzer_limited_no_path("probe:a", 7),
        analyzer_limited_no_path("probe:b", 8),
    ]));
    let stop = mixed
        .lines()
        .find(|line| line.starts_with("stop="))
        .unwrap_or_default();
    assert!(stop.contains("the arm's own producer step"), "{mixed}");
    assert!(
        !stop.contains(" remaining findings share one analyzer limit"),
        "{mixed}"
    );

    // A preview gap that carries a missing discriminator keeps its row
    // ahead of a group large enough to fill the row cap: the header counts
    // it, so the body must list it.
    let mut crowded = vec![plain.clone(), preview_weak_gap("probe:py", 30)];
    for line in 10..16 {
        crowded.push(analyzer_limited_no_path(&format!("probe:g{line}"), line));
    }
    let crowded = rendered(&output(crowded));
    assert!(
        crowded.contains("stop=6 of 8 remaining findings share one analyzer limit:"),
        "{crowded}"
    );
    assert!(crowded.contains("|id=probe:py"), "{crowded}");
    assert!(crowded.contains("|id=probe:g10"), "{crowded}");
    // The same holds for a preview gap with no discriminator: the header
    // still counts it as an unconfirmed gap.
    let mut bare_py = preview_weak_gap("probe:barepy", 31);
    bare_py.activation.missing_discriminators.clear();
    let mut crowded_bare = vec![plain.clone(), bare_py];
    for line in 10..16 {
        crowded_bare.push(analyzer_limited_no_path(&format!("probe:g{line}"), line));
    }
    let crowded_bare = rendered(&output(crowded_bare));
    assert!(
        crowded_bare.contains("stop=6 of 8 remaining findings share one analyzer limit:"),
        "{crowded_bare}"
    );
    assert!(crowded_bare.contains("id=probe:barepy"), "{crowded_bare}");
    assert!(crowded_bare.contains("|id=probe:g10"), "{crowded_bare}");

    // No finding names an edge: the generic line stays, unchanged.
    let generic = rendered(&output(vec![plain]));
    assert!(
        generic.contains("stop=ripr cannot tell from reading the code whether tests would notice"),
        "{generic}"
    );

    // Every limited finding carries the same edge: the line is true of each
    // and takes no count.
    let uniform = rendered(&output(vec![
        analyzer_limited_no_path("probe:a", 7),
        analyzer_limited_no_path("probe:b", 8),
    ]));
    assert!(
        uniform.contains(
            "stop=Tests through the public API cannot close this static-analysis limitation"
        ),
        "{uniform}"
    );
}

#[test]
fn analyzer_limitation_agent_and_human_surfaces_name_one_route() {
    let limited = analyzer_limited_no_path("probe:np", 7);
    // The finding's own next step (the semantic owner's text) says tests
    // through the public API cannot close the limitation (#17919).
    let step = crate::output::next_step::reconcile_next_step(&limited);
    assert!(
        step.starts_with(
            "Tests through the public API cannot close this static-analysis limitation"
        ),
        "{step}"
    );
    let output = output(vec![limited.clone()]);

    // #17221 owns the agent half: both `stop=` lines carry that same text.
    let check = rendered(&output);
    let explain = explained(&limited);
    for text in [&check, &explain] {
        let stop = text
            .lines()
            .find(|line| line.starts_with("stop="))
            .unwrap_or_default();
        assert!(
            stop.starts_with(
                "stop=Tests through the public API cannot close this static-analysis limitation"
            ),
            "{text}"
        );
        assert!(!stop.contains("co-located test"), "{stop}");
    }

    let note = human_note(&output);
    assert!(
        note.contains("tests through the public API cannot close ripr's tracing limitation"),
        "{note}"
    );
    assert!(
        note.contains("add a test only if an independent check"),
        "{note}"
    );
    assert!(!note.contains("add co-located tests"), "{note}");
}

#[test]
fn unreached_no_path_agent_and_human_surfaces_keep_the_co_located_test_route() {
    let unreached = unreached_no_path("probe:np", 7);
    assert_eq!(
        crate::output::next_step::analyzer_limitation_guidance(&unreached),
        None
    );
    let output = output(vec![unreached.clone()]);

    let check = rendered(&output);
    let stop = check
        .lines()
        .find(|line| line.starts_with("stop="))
        .unwrap_or_default();
    assert!(
        stop.contains("the documented route is a co-located test"),
        "{check}"
    );
    assert!(!stop.contains("analyzer limitation"), "{stop}");

    let explain = explained(&unreached);
    assert!(
        explain.contains("\nstop=no test-side gap is offered for this finding from static evidence; the documented route is a co-located test"),
        "{explain}"
    );

    let note = human_note(&output);
    assert!(
        note.contains("if none does, add co-located tests that observe the changed behavior."),
        "{note}"
    );
    assert!(!note.contains("tracing limitation"), "{note}");
}

/// #21046: an owner tested from another language keeps its producer's step on
/// both agent surfaces, not the generic same-language test route.
#[test]
fn cross_language_owner_agent_surfaces_keep_the_producer_step() {
    let mut exposed_owner = unreached_no_path("probe:ffi", 7);
    exposed_owner.static_limit_kind =
        Some(StaticLimitKind::CrossLanguageOracleVisibilityUnresolved);
    exposed_owner.recommended_next_step =
        Some("Verify the external oracle rather than adding a same-language test.".to_string());
    let expected = "stop=Verify the external oracle rather than adding a same-language test; static advisory, not runtime proof";
    for text in [
        rendered(&output(vec![exposed_owner.clone()])),
        explained(&exposed_owner),
    ] {
        assert!(text.lines().any(|line| line == expected), "{text}");
        assert!(!text.contains("co-located test"), "{text}");
    }

    // Beside a finding that names no edge the step carries its count (#20723).
    let mut plain = finding("probe:plain", ExposureClass::StaticUnknown, 3);
    plain.ripr.reach = StageEvidence::new(StageState::No, Confidence::High, "reach");
    let mixed = rendered(&output(vec![plain, exposed_owner]));
    assert!(
        mixed.contains(
            "stop=1 of 2 remaining findings share one analyzer limit: Verify the external oracle rather than adding a same-language test; 1 other does not share it"
        ),
        "{mixed}"
    );
}

/// #18998: when the producer names a direct test that ripr can read, the Note
/// keeps the test route. Saying tests cannot close the limit would contradict
/// the finding's own next step.
#[test]
fn direct_test_route_note_keeps_the_co_located_test_route() {
    let mut routed = analyzer_limited_no_path("probe:routed", 7);
    routed.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    routed.evidence.push(format!(
        "{}`matches_caret` can be called from a test in src/eval.rs",
        crate::domain::LIMITATION_DIRECT_TEST_ROUTE_PREFIX
    ));
    let step = crate::output::next_step::reconcile_next_step(&routed);
    assert!(step.contains("is one ripr can read"), "{step}");

    let note = human_note(&output(vec![routed]));
    assert!(
        note.contains("if none does, add co-located tests that observe the changed behavior."),
        "{note}"
    );
    assert!(!note.contains("tracing limitation"), "{note}");
}

#[test]
fn mixed_no_path_note_keeps_the_test_route_and_names_the_analyzer_limit() {
    let output = output(vec![
        analyzer_limited_no_path("probe:limited", 7),
        unreached_no_path("probe:unreached", 9),
    ]);
    let note = human_note(&output);
    assert!(
        note.contains("if none does, add co-located tests that observe the changed behavior; where a finding's next step says tests through the public API cannot close its limitation, add a test only for an independently confirmed gap."),
        "{note}"
    );
}

/// #20570: a finding the producer refused to report as a gap names the existing
/// assertion to check first. Both agent `stop=` lines carry that step instead
/// of the co-located-test route, which had an agent write a second test. The
/// typed stop reason decides, never the wording.
#[test]
fn unreported_gap_agent_stops_carry_the_producers_check_first_step() {
    let step = "ripr could not read whether the assertions in `encodes` run as the standard `assert_eq!`, so it does not report a gap. Check that one of them compares the changed value; add a test only if none does.";
    let mut withheld = trace_limited_infection_unknown("probe:withheld", 7);
    withheld.class = ExposureClass::StaticUnknown;
    withheld.static_limit_kind = Some(StaticLimitKind::RustAssertionContextUnresolved);
    withheld.recommended_next_step = Some(step.to_string());
    withheld.stop_reasons = vec![crate::domain::StopReason::GapEvidenceUnresolved];
    let stops = |finding: &Finding| -> Vec<String> {
        [rendered(&output(vec![finding.clone()])), explained(finding)]
            .iter()
            .map(|text| {
                text.lines()
                    .find(|line| line.starts_with("stop="))
                    .unwrap_or_default()
                    .to_string()
            })
            .collect()
    };
    let expected = format!(
        "stop={}; static advisory, not runtime proof",
        step.trim_end_matches('.')
    );
    assert_eq!(stops(&withheld), vec![expected.clone(), expected.clone()]);

    // Selected beside findings that share an analyzer limit, it still names
    // the assertion to check, not the cause of a group it is not in (#20723).
    let mut leading = withheld.clone();
    leading.confidence = 1.0;
    let beside = rendered(&output(vec![
        leading,
        analyzer_limited_no_path("probe:a", 8),
        analyzer_limited_no_path("probe:b", 9),
    ]));
    assert!(beside.lines().any(|line| line == expected), "{beside}");

    let mut control = withheld.clone();
    control.stop_reasons.clear();
    for stop in stops(&control) {
        assert!(
            stop.contains("the documented route is a co-located test"),
            "{stop}"
        );
    }
}

/// #21275: one unreadable test title makes a run incomplete. The rows are
/// still the places to look, so they print, bounded, and the terminal says
/// what they are worth.
#[test]
fn agent_incomplete_run_lists_its_limited_rows() -> Result<(), String> {
    let findings = (1..=10)
        .map(|line| finding(&format!("probe:{line}"), ExposureClass::StaticUnknown, line))
        .collect();
    let text = render(
        &outcome_output(
            crate::analysis_outcome::AnalysisOutcomeKind::PartialWithLimitations,
            findings,
        )?,
        &RiprConfig::default(),
        None,
        CheckDiffProvenance::CommittedHistory,
    );
    let rows = text
        .lines()
        .filter(|line| line.starts_with("static_unknown|"))
        .count();
    assert_eq!(rows, MIN_GAP_LINES, "{text}");
    assert!(text.contains("more limited findings not shown: "), "{text}");
    assert!(
        text.contains("\nstop=analysis incomplete; retained findings are advisory"),
        "{text}"
    );
    assert!(!text.contains("\nopen="), "{text}");
    assert!(!text.contains("\ndone="), "{text}");
    Ok(())
}

/// An incomplete run still names the explain drill-in for the finding the
/// human `Next:` and the JSON `canonical_next_action` select, so `--format
/// agent` is not the one surface without a route on a partial run.
/// Control: the complete-outcome run names the same finding.
#[test]
fn agent_incomplete_run_names_the_triage_selected_explain_route() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind::{
        CompleteWithFindings, PartialWithLimitations,
    };
    for kind in [PartialWithLimitations, CompleteWithFindings] {
        let output = outcome_output(
            kind,
            vec![finding("probe:limited", ExposureClass::StaticUnknown, 4)],
        )?;
        let text = render(
            &output,
            &RiprConfig::default(),
            None,
            CheckDiffProvenance::CommittedHistory,
        );
        assert!(
            text.contains("\nnext=ripr explain --format agent probe:limited\n"),
            "{kind:?}: {text}"
        );
        assert!(!text.contains("\ndone="), "{kind:?}: {text}");
    }
    Ok(())
}

#[path = "agent_suppression_policy_tests.rs"]
mod agent_suppression_policy_tests;

/// #19556: changed files outside a nested `--root` on agent stdout.
mod outside_root_tests;

#[test]
fn line_breaks_in_a_path_and_id_stay_inside_one_gap_row() {
    let mut gap = weak_gap("probe:src_a\nZZMARK.rs:predicate:1", 3);
    gap.probe.location = SourceLocation::new("src/a\nZZMARK.rs", 3, 1);
    gap.related_tests = vec![RelatedTest {
        name: "checks\nZZMARK".to_string(),
        file: PathBuf::from("tests/a\nZZMARK.rs"),
        line: 7,
        oracle: Some("assert!(x)".to_string()),
        oracle_kind: OracleKind::RelationalCheck,
        oracle_strength: OracleStrength::Weak,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        role: Default::default(),
        miss_support: None,
    }];
    let report = render(
        &output(vec![gap]),
        &RiprConfig::default(),
        None,
        CheckDiffProvenance::CommittedHistory,
    );
    assert!(
        report.contains("t1=tests/a ZZMARK.rs:7 checks ZZMARK"),
        "{report}"
    );
    assert!(
        !report.lines().any(|line| line.starts_with("ZZMARK")),
        "{report}"
    );
}
