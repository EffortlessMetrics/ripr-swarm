#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{render_refusal, render_with_config};
use crate::app::{CheckOutput, Mode};
use crate::config::RiprConfig;
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, DiscriminatorShape, ExposureClass, Finding,
    MissingDiscriminatorFact, Probe, ProbeFamily, ProbeId, RevealEvidence, RiprEvidence,
    SourceCurrentness, SourceLocation, StageEvidence, StageState, Summary,
};
use crate::output::suppressions::{CheckSuppressionOutcome, SuppressedCheckFinding};
use std::path::PathBuf;

fn finding(
    id: &str,
    file: &str,
    line: usize,
    column: usize,
    class: ExposureClass,
    family: ProbeFamily,
    expression: &str,
) -> Finding {
    let stage = || StageEvidence::new(StageState::Yes, Confidence::Medium, "s");
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: id.to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId(id.to_string()),
            family,
            location: SourceLocation::new(file, line, column),
            owner: None,
            delta: DeltaKind::Control,
            before: None,
            after: None,
            expression: expression.to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class,
        ripr: RiprEvidence {
            reach: stage(),
            infect: stage(),
            propagate: stage(),
            reveal: RevealEvidence {
                observe: stage(),
                discriminate: stage(),
            },
        },
        confidence: 0.5,
        evidence: Vec::new(),
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: Vec::new(),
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

fn with_discriminator(mut finding: Finding, value: &str) -> Finding {
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: value.to_string(),
        reason: "r".to_string(),
        flow_sink: None,
        drafted_boundary: None,
        shape: DiscriminatorShape::Boundary,
    }];
    finding
}

fn output(findings: Vec<Finding>) -> CheckOutput {
    CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("."),
        base: None,
        summary: Summary::default(),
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
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),
        suppression: None,
        analysis_outcome: None,
        partial_scope: None,
        analyzed_revisions: None,
    }
}

fn fixture() -> Vec<Finding> {
    vec![
        finding(
            "b",
            "src/zeta.rs",
            9,
            5,
            ExposureClass::WeaklyExposed,
            ProbeFamily::Predicate,
            "amount  >=\n threshold",
        ),
        with_discriminator(
            finding(
                "a",
                "src/alpha.rs",
                30,
                1,
                ExposureClass::ReachableUnrevealed,
                ProbeFamily::ReturnValue,
                "Ok(total)",
            ),
            "total == 0",
        ),
        finding(
            "c",
            "src/alpha.rs",
            4,
            2,
            ExposureClass::Exposed,
            ProbeFamily::Predicate,
            "covered",
        ),
        finding(
            "d",
            "src/alpha.rs",
            4,
            7,
            ExposureClass::NoStaticPath,
            ProbeFamily::ErrorPath,
            "Err(e)",
        ),
    ]
}

#[test]
fn lists_sorted_gap_lines_and_omits_exposed() {
    let mut findings = fixture();
    findings[0].missing = vec!["strong oracle".to_string()];
    let rendered = render_with_config(&output(findings), &RiprConfig::default());
    assert_eq!(
        rendered,
        "src/alpha.rs:4:7: no_static_path error_path: Err(e) -> -\n\
             src/alpha.rs:30:1: reachable_unrevealed return_value: Ok(total) -> total == 0\n\
             src/zeta.rs:9:5: weakly_exposed predicate: amount >= threshold -> strong oracle\n"
    );
}

#[test]
fn ordering_is_independent_of_finding_order() {
    let forward = render_with_config(&output(fixture()), &RiprConfig::default());
    let mut reversed = fixture();
    reversed.reverse();
    let backward = render_with_config(&output(reversed), &RiprConfig::default());
    assert_eq!(forward, backward);
    assert_eq!(forward.lines().count(), 3);
}

#[test]
fn exposed_only_and_empty_runs_print_nothing() {
    let exposed = vec![finding(
        "c",
        "src/lib.rs",
        1,
        1,
        ExposureClass::Exposed,
        ProbeFamily::Predicate,
        "x",
    )];
    assert_eq!(
        render_with_config(&output(exposed), &RiprConfig::default()),
        ""
    );
    assert_eq!(
        render_with_config(&output(Vec::new()), &RiprConfig::default()),
        ""
    );
}

#[test]
fn suppressed_and_non_current_findings_are_not_listed() {
    let mut out = output(fixture());
    out.suppression = Some(CheckSuppressionOutcome {
        policy_path: "p.toml".to_string(),
        suppressed: vec![SuppressedCheckFinding {
            finding_id: "d".to_string(),
            selector: "src/**".to_string(),
        }],
        warnings: Vec::new(),
    });
    out.findings[1].source_currentness = SourceCurrentness::BaseDeleted;
    let rendered = render_with_config(&out, &RiprConfig::default());
    assert_eq!(
        rendered,
        "# ripr: 2 finding(s) not listed: 1 suppressed by policy p.toml; 1 not current in this change (base-side or unresolved evidence). Run `ripr check --format human-full` to list every finding.\n\
             src/zeta.rs:9:5: weakly_exposed predicate: amount >= threshold -> -\n"
    );
}

/// #13819: a finding whose changed owner carries `#[mutants::skip]` is
/// not listed, matching human, JSON, SARIF and `github`; it is counted
/// once under its own reason, and a policy suppression of the same
/// finding wins.
#[test]
fn owner_opt_out_findings_are_not_listed_and_are_disclosed() {
    use crate::analysis::owner_opt_out::{OwnerOptOut, OwnerOptOutReason, OwnerOptOutScope};
    let gap_lines = |rendered: &str| -> Vec<String> {
        rendered
            .lines()
            .filter(|line| !line.starts_with("# "))
            .map(str::to_string)
            .collect()
    };
    let baseline = gap_lines(&render_with_config(
        &output(fixture()),
        &RiprConfig::default(),
    ));
    let mut out = output(fixture());
    let withheld_id = out.findings[1].id.clone();
    let withheld_prefix = format!(
        "{}:{}:",
        out.findings[1].probe.location.file.display(),
        out.findings[1].probe.location.line
    );
    assert_eq!(
        baseline
            .iter()
            .filter(|line| line.starts_with(&withheld_prefix))
            .count(),
        1,
        "fixture must list the finding before it is withheld: {baseline:?}"
    );
    out.owner_opt_outs = vec![OwnerOptOut {
        finding_id: withheld_id.clone(),
        owner: "limit".to_string(),
        reason: OwnerOptOutReason::MutantsSkip,
        scope: OwnerOptOutScope::Fn,
        scope_label: String::new(),
    }];
    let rendered = render_with_config(&out, &RiprConfig::default());
    let listed = gap_lines(&rendered);
    assert!(
        !listed.iter().any(|line| line.starts_with(&withheld_prefix)),
        "withheld finding must not be listed: {rendered}"
    );
    assert_eq!(listed.len() + 1, baseline.len(), "{rendered}");
    assert!(
        rendered.starts_with(
            "# ripr: 1 finding(s) not listed: 1 withheld by owner opt-out (owner_mutants_skip: the changed function or an enclosing scope carries #[mutants::skip])."
        ),
        "{rendered}"
    );

    // A policy suppression of the same finding wins: counted once.
    out.suppression = Some(CheckSuppressionOutcome {
        policy_path: "p.toml".to_string(),
        suppressed: vec![SuppressedCheckFinding {
            finding_id: withheld_id,
            selector: "src/**".to_string(),
        }],
        warnings: Vec::new(),
    });
    let rendered = render_with_config(&out, &RiprConfig::default());
    assert!(
        rendered.starts_with("# ripr: 1 finding(s) not listed: 1 suppressed by policy p.toml."),
        "{rendered}"
    );
}

#[test]
fn all_findings_omitted_is_never_an_empty_stream() {
    let mut out = output(fixture());
    for finding in &mut out.findings {
        finding.source_currentness = SourceCurrentness::BaseDeleted;
    }
    let total = out.findings.len();
    let rendered = render_with_config(&out, &RiprConfig::default());
    assert_all_comments(&rendered);
    assert_eq!(rendered.lines().count(), 1, "{rendered}");
    assert!(
        rendered.starts_with(&format!(
            "# ripr: {total} finding(s) not listed: {total} not current in this change"
        )),
        "{rendered}"
    );
}

#[test]
fn output_carries_no_runtime_mutation_claims() {
    let rendered = render_with_config(&output(fixture()), &RiprConfig::default());
    let lowered = rendered.to_ascii_lowercase();
    assert!(!lowered.contains("missed"), "{rendered}");
    assert!(!lowered.contains("caught"), "{rendered}");
}

fn assert_all_comments(rendered: &str) {
    assert!(!rendered.is_empty());
    assert!(
        rendered.lines().all(|line| line.starts_with("# ripr: ")),
        "{rendered}"
    );
}

#[test]
fn unanalyzed_working_tree_is_disclosed_and_matches_github_states() {
    let mut out = output(Vec::new());
    out.unanalyzed_working_tree = true;
    out.untracked_working_tree_source_paths = vec!["src/new.rs".to_string()];
    let rendered = render_with_config(&out, &RiprConfig::default());
    assert_all_comments(&rendered);
    assert!(rendered.contains("unanalyzed working tree: "), "{rendered}");
    assert!(rendered.contains("src/new.rs"), "{rendered}");
    assert_eq!(
        rendered.lines().count(),
        crate::output::github::unanalyzed_state_notes(&out).len()
    );
}

#[test]
fn gitignored_working_tree_paths_are_disclosed() {
    let mut out = output(Vec::new());
    out.ignored_working_tree_source_paths = vec!["target/gen.rs".to_string()];
    let rendered = render_with_config(&out, &RiprConfig::default());
    assert_all_comments(&rendered);
    assert!(
        rendered.contains("gitignored files not analyzed: "),
        "{rendered}"
    );
    assert!(rendered.contains("target/gen.rs"), "{rendered}");
}

#[test]
fn missing_scope_is_disclosed() {
    let mut out = output(Vec::new());
    out.no_scope_provided = true;
    let rendered = render_with_config(&out, &RiprConfig::default());
    assert_all_comments(&rendered);
    assert!(rendered.contains("no analysis scope: "), "{rendered}");
}

#[test]
fn unanalyzed_preview_language_files_are_disclosed() {
    let mut out = output(Vec::new());
    out.preview_language_advisories = vec![crate::analysis::PreviewLanguageAdvisory {
        language: "cobol".to_string(),
        file_count: 2,
        sample_paths: vec!["src/a.cobol".to_string()],
        changed_paths: Vec::new(),
        javascript_file_count: 0,
        enabled: false,
        nested_packages: Vec::new(),
    }];
    let rendered = render_with_config(&out, &RiprConfig::default());
    assert_all_comments(&rendered);
    assert!(rendered.contains("preview advisory: "), "{rendered}");
}

fn outcome(
    kind: crate::analysis_outcome::AnalysisOutcomeKind,
) -> Result<crate::analysis_outcome::AnalysisOutcome, String> {
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
        AnalysisOutcomeCounts, AnalysisRecovery, AnalysisRecoveryKind, AnalysisStage,
    };
    AnalysisOutcome::new(
        kind,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts::default(),
        vec![AnalysisLimitation::new(
            AnalysisLimitationKind::LanguageScopeUnsupported,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(AnalysisRecoveryKind::InspectFailure, "Not analyzed.")?,
        )],
    )
}

#[test]
fn incomplete_outcome_without_findings_is_a_comment() -> Result<(), String> {
    let mut out = output(Vec::new());
    out.analysis_outcome = Some(outcome(
        crate::analysis_outcome::AnalysisOutcomeKind::PartialWithLimitations,
    )?);
    let rendered = render_with_config(&out, &RiprConfig::default());
    assert_eq!(
        rendered,
        "# ripr: analysis outcome partial_with_limitations; listed gaps cover only the analyzed scope, and the absence of lines is not a clean result. Limitation: language_scope_unsupported: Not analyzed.\n"
    );
    Ok(())
}

#[test]
fn incomplete_outcome_with_findings_leads_with_the_comment() -> Result<(), String> {
    let mut out = output(fixture());
    out.analysis_outcome = Some(outcome(
        crate::analysis_outcome::AnalysisOutcomeKind::PartialWithLimitations,
    )?);
    let rendered = render_with_config(&out, &RiprConfig::default());
    let mut lines = rendered.lines();
    let first = lines.next().unwrap_or_default();
    assert!(
        first.starts_with("# ripr: analysis outcome partial_with_limitations;"),
        "{rendered}"
    );
    assert!(
        first.ends_with(
            "the absence of lines is not a clean result. Limitation: language_scope_unsupported: Not analyzed."
        ),
        "{rendered}"
    );
    assert_eq!(lines.filter(|line| !line.starts_with("# ")).count(), 3);
    Ok(())
}

fn no_candidates_outcome(
    limitations: Vec<crate::analysis_outcome::AnalysisLimitation>,
) -> Result<crate::analysis_outcome::AnalysisOutcome, String> {
    crate::analysis_outcome::AnalysisOutcome::new(
        crate::analysis_outcome::AnalysisOutcomeKind::NoBehavioralCandidates,
        crate::analysis_outcome::AnalysisIdentity::default(),
        crate::analysis_outcome::AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 1,
            ..crate::analysis_outcome::AnalysisOutcomeCounts::default()
        },
        limitations,
    )
}

#[test]
fn complete_outcome_with_limitations_is_disclosed() -> Result<(), String> {
    let mut out = output(Vec::new());
    let eol = crate::analysis_outcome::AnalysisLimitation::new(
        crate::analysis_outcome::AnalysisLimitationKind::EolOnlyChurn,
        crate::analysis_outcome::AnalysisStage::LanguageAdapter,
        crate::analysis_outcome::AnalysisRecovery::new(
            crate::analysis_outcome::AnalysisRecoveryKind::InspectFailure,
            "Line endings only.",
        )?,
    );
    out.analysis_outcome = Some(no_candidates_outcome(vec![eol])?);
    let rendered = render_with_config(&out, &RiprConfig::default());
    assert_all_comments(&rendered);
    assert!(
        rendered.contains("analysis complete; advisory limitation(s) follow"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn complete_outcome_without_limitations_and_no_gaps_prints_nothing() -> Result<(), String> {
    let mut out = output(Vec::new());
    // The changed file is Rust source that was examined, so the empty
    // stream is the clean shape.
    out.summary.changed_rust_files = 1;
    out.analysis_outcome = Some(no_candidates_outcome(Vec::new())?);
    assert_eq!(render_with_config(&out, &RiprConfig::default()), "");
    Ok(())
}

/// #17736: the same complete outcome over a changed file that is no
/// analyzable source examined nothing, so it is not printed as zero bytes.
#[test]
fn complete_outcome_that_examined_no_source_says_nothing_was_analyzed() -> Result<(), String> {
    let mut out = output(Vec::new());
    out.analysis_outcome = Some(no_candidates_outcome(Vec::new())?);
    assert_eq!(
        render_with_config(&out, &RiprConfig::default()),
        "# ripr: nothing analyzed: No changed source was analyzed (no analyzable source in scope). This is NOT a clean result; no behavior was examined.\n"
    );
    Ok(())
}

#[test]
fn severity_off_findings_are_not_listed() {
    // Parsed config rejects `off` for findings, so the filter is pinned
    // by constructing the resolved severity directly.
    let mut config = RiprConfig::default();
    config.severity.findings.weakly_exposed = crate::config::ConfigSeverity::Off;
    let rendered = render_with_config(&output(fixture()), &config);
    assert!(!rendered.contains("weakly_exposed"), "{rendered}");
    assert_eq!(rendered.lines().count(), 2, "{rendered}");
}

#[test]
fn comment_like_expression_stays_on_a_gap_line() {
    let findings = vec![finding(
        "x",
        "src/lib.rs",
        1,
        1,
        ExposureClass::WeaklyExposed,
        ProbeFamily::Predicate,
        "# not a comment",
    )];
    let rendered = render_with_config(&output(findings), &RiprConfig::default());
    assert!(rendered.starts_with("src/lib.rs:1:1: "), "{rendered}");
}

#[test]
fn refusal_is_one_comment_line_never_a_gap() {
    let notice = crate::core_error::CoreError::repository_root_unusable("boom")
        .refusal_notice(&crate::config::config_error_summary);
    assert_eq!(
        render_refusal(&notice),
        "# ripr run refused: run_status=repository_root_unusable; repair_route=analysis/repository-root; boom\n"
    );
}
