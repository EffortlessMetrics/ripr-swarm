#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::analysis_outcome::{
    AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
    AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};
use crate::app::{CheckOutput, Mode};
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, ExposureClass, Probe, ProbeFamily, ProbeId,
    RevealEvidence, RiprEvidence, SourceLocation, StageEvidence, StageState, Summary, SymbolId,
};
use std::path::PathBuf;

/// Component joining, asserted on a path built the way the confinement guard
/// builds one: `PathBuf::push` per component, so the stored separator is the
/// platform's.
#[test]
fn portable_relative_path_joins_components_with_forward_slashes() {
    let mut path = PathBuf::new();
    for part in ["crates", "ripr", "src", "lib.rs"] {
        path.push(part);
    }
    assert_eq!(
        portable_relative_path(&path),
        "crates/ripr/src/lib.rs",
        "stored form was {path:?}"
    );
    assert_eq!(
        portable_relative_path(Path::new("src/lib.rs")),
        "src/lib.rs"
    );
    assert_eq!(portable_relative_path(Path::new("lib.rs")), "lib.rs");
    // A redundant leading `./` is dropped so `changed_seams[].file` renders
    // the same file identically to `changed_files[].path`, which never
    // carries one.
    assert_eq!(
        portable_relative_path(Path::new("./src/lib.rs")),
        "src/lib.rs"
    );
    // An unstripped absolute path must keep its root so a consumer cannot
    // join it against `report.root` and land on a sibling location.
    #[cfg(unix)]
    {
        let absolute = std::env::temp_dir().join("src").join("lib.rs");
        let rendered = portable_relative_path(&absolute);
        assert!(
            rendered.starts_with('/'),
            "absolute path must keep its root: {rendered}"
        );
        assert!(
            rendered.ends_with("src/lib.rs"),
            "absolute path must keep its tail: {rendered}"
        );
        assert_ne!(rendered, "src/lib.rs");
    }
    assert_eq!(
        portable_relative_path(Path::new("../outside.rs")),
        "../outside.rs"
    );
    assert_eq!(portable_relative_path(Path::new("/")), "/");
}

/// The separator defect is only *observable* on Windows: there, and only
/// there, does a component-built `PathBuf` store a backslash. On Unix the
/// stored form is already `/`, so no Unix assertion can distinguish this
/// function from the previous `display()` rendering. Asserting that
/// explicitly is more honest than a cross-platform test that proves nothing
/// on one of them.
#[cfg(windows)]
#[test]
fn portable_relative_path_replaces_the_windows_separator() {
    let mut path = PathBuf::new();
    path.push("src");
    path.push("lib.rs");
    assert!(
        path.display().to_string().contains('\\'),
        "precondition: Windows stores a backslash, got {path:?}"
    );
    assert_eq!(portable_relative_path(&path), "src/lib.rs");
}

/// A backslash is a legal filename character on Unix, so it must survive as
/// data. This is why the implementation joins components instead of
/// string-replacing `\` — a blind replacement would rewrite a real filename.
#[cfg(unix)]
#[test]
fn portable_relative_path_keeps_a_unix_filename_containing_a_backslash() {
    let mut path = PathBuf::new();
    path.push("src");
    path.push(r"od\d.rs");
    assert_eq!(portable_relative_path(&path), r"src/od\d.rs");
}

fn check_output_with_finding(root: PathBuf, file: PathBuf) -> CheckOutput {
    let mut finding = sample_finding();
    finding.probe.location.file = file;
    CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root,
        base: None,
        summary: Summary {
            probes: 1,
            weakly_exposed: 1,
            ..Summary::default()
        },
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
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    }
}

fn report_for(root: PathBuf, file: PathBuf) -> DiffReport {
    build_diff_report(
        &check_output_with_finding(root, file),
        "origin/main",
        "HEAD",
        vec![DiffChangedFile {
            path: "src/lib.rs".to_string(),
            added_lines: vec![2],
            removed_lines: vec![2],
            added_count: 1,
            removed_count: 1,
        }],
        "target/ripr/receipts/diff-first-origin-main-HEAD.json".to_string(),
    )
}

#[test]
fn changed_seams_strip_an_absolute_root_before_portable_rendering() {
    let root = std::env::temp_dir().join("ripr-diff-abs-root-unit");
    assert!(
        root.is_absolute(),
        "precondition: temp_dir must be absolute, got {root:?}"
    );
    let file = root.join("src").join("lib.rs");
    let report = report_for(root.clone(), file);
    assert_eq!(report.changed_files[0].path, "src/lib.rs");
    assert_eq!(report.changed_seams[0].file, "src/lib.rs");
    assert_eq!(report.changed_seams[0].line, 2);
    let root_text = root.to_string_lossy();
    let leaked = root_text.trim_start_matches(['/', '\\']);
    assert!(
        !report.changed_seams[0].file.contains(leaked),
        "absolute root leaked into changed_seams: {} vs root {root:?}",
        report.changed_seams[0].file
    );
    let human = render_diff_report_human(&report);
    assert!(
        human.contains("src/lib.rs:2"),
        "human output must use the workspace-relative seam path: {human}"
    );
}

#[test]
fn changed_seams_keep_a_relative_root_prefix() {
    let report = report_for(PathBuf::from("repo"), PathBuf::from("repo/src/lib.rs"));
    assert_eq!(report.changed_seams[0].file, "repo/src/lib.rs");
    assert_eq!(report.changed_seams[0].line, 2);
}

/// The raw characters a hostile file name would emit to the terminal.
fn raw_terminal_controls(text: &str) -> Vec<char> {
    text.chars()
        .filter(|ch| {
            (ch.is_control() && *ch != '\n' && *ch != '\t')
                || matches!(
                    *ch,
                    '\u{061c}'
                        | '\u{200e}'..='\u{200f}'
                        | '\u{202a}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
        .collect()
}

#[test]
fn human_report_escapes_terminal_controls_from_a_hostile_file_name() -> Result<(), String> {
    let hostile = "repo/src/e\u{1b}]0;PWNED\u{07}\u{1b}[31mx\u{1b}[2J\u{202e}.rs";
    let report = report_for(PathBuf::from("repo"), PathBuf::from(hostile));
    // `report_for` keeps `changed_files` plain; the hostile name rides on
    // the changed seam's file, which the human report prints.
    assert!(
        report.changed_seams[0].file.contains('\u{1b}'),
        "precondition: the seam carries the raw hostile path: {:?}",
        report.changed_seams[0].file
    );
    assert!(
        render_diff_report_human_unescaped(&report).contains('\u{1b}'),
        "precondition: the unescaped body carries raw ESC"
    );
    let human = render_diff_report_human(&report);
    let raw = raw_terminal_controls(&human);
    assert!(raw.is_empty(), "raw control/bidi chars {raw:?} in: {human}");
    assert!(
        human.contains("e\\u{1b}]0;PWNED\\u{07}\\u{1b}[31mx\\u{1b}[2J\\u{202e}.rs"),
        "hostile path must render with the check report's \\u{{XX}} spelling: {human}"
    );
    // The machine format keeps the raw value for its own encoder.
    let json = render_diff_report_json(&report)?;
    let value: serde_json::Value =
        serde_json::from_str(&json).map_err(|err| format!("diff json parses: {err}"))?;
    assert_eq!(
        value["changed_seams"][0]["file"].as_str(),
        Some(report.changed_seams[0].file.as_str()),
        "JSON keeps the raw path"
    );
    Ok(())
}

#[test]
fn human_report_for_a_plain_file_name_is_unchanged_by_the_escape() {
    let report = report_for(PathBuf::from("repo"), PathBuf::from("repo/src/lib.rs"));
    let human = render_diff_report_human(&report);
    assert_eq!(human, render_diff_report_human_unescaped(&report));
    assert!(human.contains('\n') && raw_terminal_controls(&human).is_empty());
}

#[test]
fn changed_seams_do_not_truncate_an_outside_root_path() {
    let root = std::env::temp_dir().join("ripr-diff-abs-root-unit");
    let outside = std::env::temp_dir()
        .join("ripr-diff-abs-sibling")
        .join("src")
        .join("lib.rs");
    let report = report_for(root, outside.clone());
    assert_eq!(
        report.changed_seams[0].file,
        portable_relative_path(&outside)
    );
    assert_ne!(report.changed_seams[0].file, "src/lib.rs");
    #[cfg(unix)]
    assert!(
        report.changed_seams[0].file.starts_with('/'),
        "outside-root absolute path must keep its root: {}",
        report.changed_seams[0].file
    );
}

#[test]
fn changed_seams_do_not_truncate_a_parent_escape() {
    let root = std::env::temp_dir().join("ripr-diff-abs-root-unit");
    let escaped = root.join("..").join("outside.rs");
    let report = report_for(root, escaped.clone());
    assert_eq!(
        report.changed_seams[0].file,
        portable_relative_path(&escaped)
    );
    assert_ne!(report.changed_seams[0].file, "outside.rs");
    assert!(
        report.changed_seams[0].file.contains(".."),
        "parent escape must remain visible: {}",
        report.changed_seams[0].file
    );
}

#[cfg(unix)]
#[test]
fn changed_seams_keep_a_unix_backslash_filename_under_an_absolute_root() {
    let root = std::env::temp_dir().join("ripr-diff-abs-root-unit");
    let file = root.join("src").join(r"od\d.rs");
    let report = report_for(root, file);
    assert_eq!(report.changed_seams[0].file, r"src/od\d.rs");
}

#[test]
fn diff_report_missing_analysis_outcome_fails_closed() -> Result<(), String> {
    // A report with no analysis outcome must never read complete or
    // consumable: unknown state, unknown diff, blocked downstream, and no
    // analysis_outcome key at all (the key is skipped when None).
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 1,
            weakly_exposed: 1,
            ..Summary::default()
        },
        findings: vec![sample_finding()],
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
    };
    // `ripr diff` refuses before it builds a report from this.
    let refusal = missing_outcome(&output)
        .ok_or("an output without an analysis outcome must be refused")?
        .to_string();
    assert!(refusal.contains("no analysis outcome"), "{refusal}");
    let report = build_diff_report(
        &output,
        "origin/main",
        "HEAD",
        vec![DiffChangedFile {
            path: "src/lib.rs".to_string(),
            added_lines: vec![2],
            removed_lines: vec![2],
            added_count: 1,
            removed_count: 1,
        }],
        "target/ripr/receipts/diff-first-origin-main-HEAD.json".to_string(),
    );

    let json = render_diff_report_json(&report)?;
    let value: serde_json::Value =
        serde_json::from_str(&json).map_err(|error| format!("parse diff report: {error}"))?;
    assert_eq!(
        value["run_status"],
        serde_json::Value::String("diff_unknown_full_repo_limited".to_string())
    );
    assert_eq!(
        value["runtime_status"]["diff"]["state"],
        serde_json::Value::String("diff_unknown".to_string())
    );
    assert_eq!(
        value["runtime_status"]["diff"]["downstream_consumable"],
        serde_json::Value::Bool(false)
    );
    assert_eq!(
        value["receipt"]["outcome_hint"],
        serde_json::Value::String("diff_unknown/full_repo_limited".to_string())
    );
    assert!(
        value.get("analysis_outcome").is_none(),
        "a missing outcome must not serialize an analysis_outcome key: {json}"
    );

    let human = render_diff_report_human(&report);
    assert!(human.contains("RIPR diff status: diff_unknown_full_repo_limited"));
    assert!(!human.contains("analysis outcome:"));
    Ok(())
}

#[test]
fn diff_report_complete_outcome_reads_complete_and_consumable() -> Result<(), String> {
    // Positive control for the complete arm: a present complete outcome
    // keeps the complete tokens, so the unknown arm above cannot regress
    // into claiming everything unknown.
    let outcome = AnalysisOutcome::new(
        AnalysisOutcomeKind::CompleteNoFindings,
        AnalysisIdentity {
            input_identity: Some("sha256:fixture".to_string()),
            ..AnalysisIdentity::default()
        },
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 2,
            candidate_line_count: 1,
            ..AnalysisOutcomeCounts::default()
        },
        Vec::new(),
    )?;
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary::default(),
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
        analysis_outcome: Some(outcome),
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    };
    assert!(missing_outcome(&output).is_none());
    let report = build_diff_report(
        &output,
        "origin/main",
        "HEAD",
        Vec::new(),
        "target/ripr/receipts/test.json".to_string(),
    );

    let json = render_diff_report_json(&report)?;
    assert!(json.contains(r#""run_status": "diff_complete_full_repo_limited""#));
    assert!(json.contains(r#""state": "diff_complete""#));
    assert!(json.contains(r#""downstream_consumable": true"#));
    assert!(json.contains(r#""outcome_hint": "diff_complete/full_repo_limited""#));
    assert!(json.contains(r#""analysis_complete": true"#));
    assert!(json.contains(r#""kind": "complete_no_findings""#));

    let human = render_diff_report_human(&report);
    assert!(human.contains("RIPR diff status: diff_complete_full_repo_limited"));
    assert!(human.contains("full repo context: full_repo_limited"));
    assert!(human.contains(
        "only the changed files were analyzed. For whole-repository context run `ripr check --format repo-exposure-summary-json`."
    ));
    assert!(human.contains("receipt: not written (`ripr diff` writes no receipt file)"));
    assert!(
        !human.contains("target/ripr/receipts/"),
        "human diff output must not name a receipt file it never writes: {human}"
    );
    Ok(())
}

#[test]
fn diff_report_projects_incomplete_analysis_outcome() -> Result<(), String> {
    let limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::CombinedHunkUnsupported,
        AnalysisStage::DiffParse,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::UseTwoWayDiff,
            "Re-run against a two-way diff of the merge result.",
        )?,
    )
    .with_path("src/lib.rs")?
    .with_affected_items(1)?;
    let outcome = AnalysisOutcome::new(
        AnalysisOutcomeKind::UnsupportedInput,
        AnalysisIdentity {
            input_identity: Some("sha256:fixture".to_string()),
            ..AnalysisIdentity::default()
        },
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 2,
            ..AnalysisOutcomeCounts::default()
        },
        vec![limitation],
    )?;
    let report = build_diff_report(
        &CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.1".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("repo"),
            base: None,
            summary: Summary::default(),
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
            analysis_outcome: Some(outcome),
            partial_scope: None,
            file_fact_cache: None,
            dispatched_preview_languages: Vec::new(),

            analyzed_revisions: None,
        },
        "origin/main",
        "HEAD",
        Vec::new(),
        "target/ripr/receipts/test.json".to_string(),
    );

    let json = render_diff_report_json(&report)?;
    let value: serde_json::Value =
        serde_json::from_str(&json).map_err(|error| format!("parse diff report: {error}"))?;
    assert!(json.contains(r#""run_status": "diff_incomplete_full_repo_limited""#));
    assert!(json.contains(r#""state": "diff_incomplete""#));
    assert_eq!(
        value["runtime_status"]["state"],
        serde_json::Value::String("diff_incomplete_full_repo_limited".to_string())
    );
    assert_eq!(
        value["runtime_status"]["diff"]["downstream_consumable"],
        serde_json::Value::Bool(false)
    );
    assert!(json.contains(r#""outcome_hint": "diff_incomplete/full_repo_limited""#));
    assert!(json.contains(r#""analysis_outcome""#));
    assert!(json.contains(r#""analysis_complete": false"#));
    assert!(json.contains(r#""outcome": {"#));
    assert!(json.contains(r#""kind": "unsupported_input""#));
    assert!(json.contains(r#""kind": "combined_hunk_unsupported""#));

    let human = render_diff_report_human(&report);
    assert!(human.contains("analysis outcome: unsupported_input (analysis incomplete)."));
    assert!(human.contains("zero findings is not a clean result"));
    assert!(human.contains("recovery: use_two_way_diff"));
    assert!(human.contains("Re-run against a two-way diff"));
    Ok(())
}

// #4952: an EOL-only churn disclosure rides on a complete outcome, so the
// diff report must not contradict a complete outcome with the
// incomplete-scope hedge while still naming the limitation.
#[test]
fn diff_report_complete_outcome_with_eol_only_disclosure_drops_the_incomplete_hedge()
-> Result<(), String> {
    let limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::EolOnlyChurn,
        AnalysisStage::DiffParse,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::Retry,
            "Normalize line endings and re-run the analysis.",
        )?,
    )
    .with_affected_items(1)?;
    let outcome = AnalysisOutcome::new(
        AnalysisOutcomeKind::CompleteWithFindings,
        AnalysisIdentity {
            input_identity: Some("sha256:fixture".to_string()),
            ..AnalysisIdentity::default()
        },
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 2,
            finding_count: 1,
            ..AnalysisOutcomeCounts::default()
        },
        vec![limitation],
    )?;
    let report = build_diff_report(
        &CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.1".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("repo"),
            base: None,
            summary: Summary::default(),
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
            analysis_outcome: Some(outcome),
            partial_scope: None,
            file_fact_cache: None,
            dispatched_preview_languages: Vec::new(),

            analyzed_revisions: None,
        },
        "origin/main",
        "HEAD",
        Vec::new(),
        "target/ripr/receipts/test.json".to_string(),
    );

    let human = render_diff_report_human(&report);
    assert!(human.contains("analysis outcome: complete_with_findings (analysis complete)."));
    assert!(
        !human.contains("zero findings is not a clean result"),
        "a complete outcome must not carry the incomplete-scope hedge: {human}"
    );
    assert!(human.contains("limitation: eol_only_churn at diff_parse"));
    Ok(())
}

fn sample_finding() -> crate::domain::Finding {
    crate::domain::Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:src_lib_rs:2:predicate".to_string(),
        canonical_gap: Some(crate::domain::FindingCanonicalGap {
            id: "gap:src-lib-rs:predicate".to_string(),
            language: "rust".to_string(),
            file: "src/lib.rs".to_string(),
            owner: "over_threshold".to_string(),
            behavior_kind: "predicate_boundary".to_string(),
            probe_kind: "predicate".to_string(),
            normalized_discriminator: "amount == threshold".to_string(),
        }),
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:2:predicate".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 5),
            owner: Some(SymbolId("src::over_threshold".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: Some("amount >= threshold".to_string()),
            after: Some("amount > threshold".to_string()),
            expression: "amount >= threshold".to_string(),
            expected_sinks: vec!["return_value".to_string()],
            required_oracles: vec!["equality_boundary".to_string()],
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: StageEvidence::new(
                StageState::Yes,
                Confidence::Medium,
                "related test reaches owner",
            ),
            infect: StageEvidence::new(
                StageState::Weak,
                Confidence::Medium,
                "changed value is not exact",
            ),
            propagate: StageEvidence::new(
                StageState::Yes,
                Confidence::Medium,
                "return value is visible",
            ),
            reveal: RevealEvidence {
                observe: StageEvidence::new(
                    StageState::Weak,
                    Confidence::Medium,
                    "broad assertion observes value",
                ),
                discriminate: StageEvidence::new(
                    StageState::No,
                    Confidence::Medium,
                    "missing equality boundary",
                ),
            },
        },
        confidence: 0.70,
        evidence: vec!["related test reaches owner".to_string()],
        missing: vec!["missing discriminator amount == threshold".to_string()],
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: Vec::new(),
        recommended_next_step: Some("Add equality-boundary assertion.".to_string()),
        language: None,
        language_status: None,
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

// RIPR-SPEC-0082 tests: preview-language JSON disclosure
#[test]
fn diff_report_includes_preview_languages_when_ts_files_in_scope() -> Result<(), String> {
    use crate::analysis::PreviewLanguageAdvisory;
    let report = build_diff_report(
        &CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.1".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("repo"),
            base: None,
            summary: Summary::default(),
            findings: vec![],
            preview_language_advisories: vec![PreviewLanguageAdvisory {
                language: "typescript".to_string(),
                file_count: 2,
                sample_paths: vec!["src/discount.ts".to_string()],
                changed_paths: Vec::new(),
                javascript_file_count: 0,
                enabled: true,
                nested_packages: Vec::new(),
            }],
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
            // The advisory below is enabled with routed files and no failure
            // run: model the real pipeline's boundary-complete row so this
            // disclosure-shape test keeps asserting the analyzed caveat.
            dispatched_preview_languages: vec!["typescript".to_string()],

            analyzed_revisions: None,
        },
        "origin/main",
        "HEAD",
        vec![],
        "target/ripr/receipts/test.json".to_string(),
    );

    let json = render_diff_report_json(&report)?;
    assert!(
        json.contains(r#""preview_languages""#),
        "expected preview_languages in JSON; got:\n{json}"
    );
    assert!(
        json.contains(r#""language": "typescript""#),
        "expected language=typescript; got:\n{json}"
    );
    assert!(
        json.contains(r#""file_count": 2"#),
        "expected file_count=2; got:\n{json}"
    );
    assert!(
        json.contains(r#""category": "preview_language_advisory""#),
        "expected category; got:\n{json}"
    );
    assert!(
        json.contains("preview adapter; advisory"),
        "expected why note; got:\n{json}"
    );
    Ok(())
}

#[test]
fn diff_report_omits_preview_languages_for_pure_rust_scope() -> Result<(), String> {
    let report = build_diff_report(
        &CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.1".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("repo"),
            base: None,
            summary: Summary::default(),
            findings: vec![],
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
        },
        "origin/main",
        "HEAD",
        vec![],
        "target/ripr/receipts/test.json".to_string(),
    );

    let json = render_diff_report_json(&report)?;
    assert!(
        !json.contains("preview_languages"),
        "pure-Rust scope must not emit preview_languages in JSON; got:\n{json}"
    );
    Ok(())
}

#[test]
fn diff_report_root_renders_through_display_path() {
    // #9806: `ripr_diff.root` uses the check-JSON renderer, which escapes
    // `%` on every host, so the raw `display()` spelling fails here.
    let report = report_for(
        PathBuf::from("repo%41"),
        PathBuf::from("repo%41/src/lib.rs"),
    );
    assert_eq!(report.root, "repo%2541");
}

/// #20589: a seam with the advice and evidence of an earlier one names that
/// seam; a difference in either prints both lines, and JSON keeps every field.
#[test]
fn a_repeated_seam_advice_points_at_the_seam_that_printed_it() -> Result<(), String> {
    let mut report = report_for(PathBuf::from("repo"), PathBuf::from("repo/src/lib.rs"));
    let mut first = report.changed_seams[0].clone();
    first.seam_id = "probe:one".to_string();
    first.recommended_next_step = Some("Check the boundary.".to_string());
    first.evidence = vec!["a test observes a value".to_string()];
    let mut same = first.clone();
    same.seam_id = "probe:two".to_string();
    let mut other_evidence = first.clone();
    other_evidence.seam_id = "probe:three".to_string();
    other_evidence.evidence = vec!["no test observes a value".to_string()];
    let mut other_step = first.clone();
    other_step.seam_id = "probe:four".to_string();
    other_step.recommended_next_step = Some("Check the error.".to_string());
    // Rows without a next action never claim to share one.
    let mut no_step = first.clone();
    no_step.seam_id = "probe:five".to_string();
    no_step.recommended_next_step = None;
    no_step.evidence = vec!["nothing to do here".to_string()];
    let mut no_step_again = no_step.clone();
    no_step_again.seam_id = "probe:six".to_string();
    // A shared action without evidence does not claim shared evidence.
    let mut no_evidence = first.clone();
    no_evidence.seam_id = "probe:seven".to_string();
    no_evidence.recommended_next_step = Some("Check the call.".to_string());
    no_evidence.evidence = Vec::new();
    let mut no_evidence_again = no_evidence.clone();
    no_evidence_again.seam_id = "probe:eight".to_string();
    report.changed_seams = vec![
        first,
        same,
        other_evidence,
        other_step,
        no_step,
        no_step_again,
        no_evidence,
        no_evidence_again,
    ];

    let human = render_diff_report_human(&report);
    assert_eq!(
        human
            .matches("    next action: Check the boundary.\n")
            .count(),
        2,
        "{human}"
    );
    assert_eq!(
        human
            .matches("    next action and evidence: same as probe:one above\n")
            .count(),
        1,
        "{human}"
    );
    assert!(
        human.contains("    next action: same as probe:seven above\n"),
        "{human}"
    );
    assert!(
        human.contains("    evidence: no test observes a value\n")
            && human.contains("    next action: Check the error.\n"),
        "{human}"
    );
    assert_eq!(
        human.matches("    evidence: nothing to do here\n").count(),
        2,
        "{human}"
    );
    assert_eq!(
        render_diff_report_json(&report)?
            .matches("Check the boundary.")
            .count(),
        3
    );
    Ok(())
}
