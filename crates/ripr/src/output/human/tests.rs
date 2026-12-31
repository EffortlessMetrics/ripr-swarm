#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{push_after_paragraph, render_full_with_config};
use super::{render, render_finding, render_header_summary, render_with_config, terminal_safe};
use crate::analysis::PreviewLanguageAdvisory;
use crate::app::{CheckOutput, Mode};
use crate::config::RiprConfig;
use crate::domain::{
    ActivationEvidence, CALLEE_ONLY_REACH_PREFIX, Confidence, DeltaKind, DiscriminatorShape,
    ExposureClass, Finding, FindingCanonicalGap, FlowSinkFact, FlowSinkKind, LanguageFileCount,
    LanguageId, LanguageStatus, MISSING_DISCRIMINATOR_VALUE_PREFIX, MissingDiscriminatorFact,
    OracleKind, OracleStrength, Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence,
    RiprEvidence, SourceLocation, StageEvidence, StageState, StopReason, Summary, SymbolId,
    ValueContext, ValueFact,
};
use std::path::{Path, PathBuf};

#[test]
fn terminal_safe_escapes_controls_and_bidi_but_keeps_lines_and_tabs() {
    let hostile = "ok\u{1b}[2J\u{1b}]0;title\u{7}\r\u{202e}rev\u{2066}x\n\tkept".to_string();
    let safe = terminal_safe(hostile);
    assert_eq!(
        safe,
        "ok\\u{1b}[2J\\u{1b}]0;title\\u{07}\\u{0d}\\u{202e}rev\\u{2066}x\n\tkept"
    );
    // Ordinary text, including non-ASCII, is returned unchanged.
    let plain = "café — 日本語 ✓\n  - related test tests/t.rs:3 t\n".to_string();
    assert_eq!(terminal_safe(plain.clone()), plain);
}

#[test]
fn render_includes_summary_counts_and_empty_findings_message() {
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 8,
            exposed: 1,
            weakly_exposed: 2,
            reachable_unrevealed: 1,
            no_static_path: 1,
            static_unknown: 1,
            infection_unknown: 1,
            propagation_unknown: 1,
            ..Summary::default()
        },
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
    };

    let rendered = render(&output);

    assert!(rendered.contains("mode: draft"));
    // RIPR-SPEC-0255 (#7536): built-in defaults are an explicit absence —
    // no config line, never a fake path.
    assert!(!rendered.contains("\nconfig:"));
    // #8165 (superseding the #4322 header wording on this surface): the
    // bounded summary uses plain words, sums the unknown classes into
    // one `unknown` bucket, and keeps the unsuppressed/total denominator.
    assert!(rendered.contains(
        "Summary: 8 changed behaviors checked: 1 appear noticed by tests, 2 partly noticed, 1 reached but not noticed, 1 no test path, 3 unclear. 0 found, 0 suppressed by your settings"
    ));
    assert!(rendered.contains("No findings: ripr checked no changed behavior."));
    assert!(!rendered.contains("Next:"));
}

fn empty_range_output(
    base: Option<&str>,
    kind: crate::analysis_outcome::AnalysisOutcomeKind,
    changed_file_count: u64,
) -> Result<CheckOutput, String> {
    use crate::analysis_outcome::{AnalysisIdentity, AnalysisOutcome, AnalysisOutcomeCounts};
    let outcome = AnalysisOutcome::new(
        kind,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count,
            ..AnalysisOutcomeCounts::default()
        },
        Vec::new(),
    )?;
    Ok(CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: base.map(str::to_string),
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
        analysis_outcome: Some(outcome),
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: base.map(|base| crate::analysis::AnalyzedRevisions {
            base_ref: base.to_string(),
            base_commit: Some("1a2b3c4d5e6f".to_string()),
            merge_base_commit: None,
            loaded_diff_origin: None,
            head_commit: Some("1a2b3c4d5e6f".to_string()),
            working_tree: false,
            ..Default::default()
        }),
    })
}

/// An incomplete analysis must not headline "checked no changed behavior":
/// that contradicts the `Analysis outcome` line above it, so both human
/// forms say the result is not clean instead.
#[test]
fn incomplete_analysis_does_not_claim_no_changed_behavior() -> Result<(), String> {
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
        AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let mut output = empty_range_output(None, AnalysisOutcomeKind::NoScope, 0)?;
    output.analysis_outcome = Some(AnalysisOutcome::new(
        AnalysisOutcomeKind::UnsupportedInput,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts::default(),
        vec![AnalysisLimitation::new(
            AnalysisLimitationKind::MalformedDiff,
            AnalysisStage::DiffParse,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::Retry,
                "Provide a valid unified diff and re-run the analysis.",
            )?,
        )],
    )?);
    for rendered in [
        render(&output),
        render_full_with_config(&output, &RiprConfig::default()),
    ] {
        assert!(rendered.contains("analysis incomplete"));
        assert!(rendered.contains("this is not a clean result"));
        assert!(!rendered.contains("ripr checked no changed behavior"));
    }
    Ok(())
}

/// #14265: a base that already contains HEAD (a branch behind its base,
/// or merged into it) gets its own headline in both human forms. The
/// three neighbouring states keep theirs: base commit equal to HEAD
/// (#13036), the same commits read through the working tree, and a
/// range that did change files.
#[test]
fn a_base_that_already_contains_head_names_that_cause_in_the_headline() -> Result<(), String> {
    const CONTAINED: &str = "Nothing to check: HEAD is already contained in the comparison base, so the diff from their merge base is empty (no changed files) and ripr examined no behavior.\n";
    const EMPTY_DIFF: &str = "Nothing to check: the diff against the comparison base is empty";
    const NO_LANGUAGE: &str =
        "Nothing to check: no changed source file in a language ripr analyzes was available";
    let config = RiprConfig::default();
    let no_scope = crate::analysis_outcome::AnalysisOutcomeKind::NoScope;
    let behind = |working_tree: bool| crate::analysis::AnalyzedRevisions {
        base_ref: "origin/main".to_string(),
        base_commit: Some("9f8e7d6c5b4a".to_string()),
        merge_base_commit: Some("1a2b3c4d5e6f".to_string()),
        loaded_diff_origin: None,
        head_commit: Some("1a2b3c4d5e6f".to_string()),
        working_tree,
        ..Default::default()
    };

    let mut contained = empty_range_output(Some("origin/main"), no_scope, 0)?;
    contained.analyzed_revisions = Some(behind(false));
    let same_commit = empty_range_output(Some("origin/main"), no_scope, 0)?;
    let mut working_tree = contained.clone();
    working_tree.analyzed_revisions = Some(behind(true));
    // A docs-only range: files changed, none in an analyzed language.
    let mut changed_files = empty_range_output(
        Some("origin/main"),
        crate::analysis_outcome::AnalysisOutcomeKind::NoChangedLines,
        1,
    )?;
    changed_files.analyzed_revisions = Some(behind(false));

    for (label, output, headline) in [
        ("contained", &contained, CONTAINED),
        ("same commit", &same_commit, EMPTY_DIFF),
        ("working tree", &working_tree, NO_LANGUAGE),
        ("changed files", &changed_files, NO_LANGUAGE),
    ] {
        for rendered in [
            render_with_config(output, &config),
            render_full_with_config(output, &config),
        ] {
            assert!(rendered.contains(headline), "{label}: {rendered}");
            if (headline == CONTAINED || headline == EMPTY_DIFF)
                && rendered.contains("submodule pointer changes")
            {
                return Err(format!(
                    "{label}: skipped-file caveat on an empty range: {rendered}"
                ));
            }
            for other in [CONTAINED, EMPTY_DIFF, NO_LANGUAGE] {
                if other != headline {
                    assert!(!rendered.contains(other), "{label}: {rendered}");
                }
            }
        }
    }
    Ok(())
}

/// #9033: an explicit `--base` whose range holds no analyzable changed
/// files (for example `--base HEAD`) must say so, not end on the bare "No
/// diff-derived static exposure probes found." line, and must not claim
/// that no behavior changed: `NoScope` with zero changed files also covers
/// ranges that only delete files. Both human forms and the working-tree
/// read carry the narrower note.
#[test]
fn explicit_base_with_an_empty_range_explains_the_empty_result() -> Result<(), String> {
    let config = RiprConfig::default();
    let range = empty_range_output(
        Some("HEAD"),
        crate::analysis_outcome::AnalysisOutcomeKind::NoScope,
        0,
    )?;
    let mut worktree = range.clone();
    worktree.analyzed_revisions = Some(crate::analysis::AnalyzedRevisions {
        base_ref: "HEAD".to_string(),
        base_commit: Some("1a2b3c4d5e6f".to_string()),
        merge_base_commit: None,
        loaded_diff_origin: None,
        head_commit: Some("1a2b3c4d5e6f".to_string()),
        working_tree: true,
        ..Default::default()
    });
    let cases = [
        (
            &range,
            "Note: `HEAD...HEAD` has no analyzable changed files, so there was nothing to analyze.",
            // #13036: a Git range whose base commit is HEAD is empty by
            // construction, so the headline names the empty diff.
            "Nothing to check: the diff against the comparison base is empty",
            false,
        ),
        (
            &worktree,
            "Note: the working tree has no analyzable changed files against `HEAD`, so there was nothing to analyze.",
            "Nothing to check: no changed source file in a language ripr analyzes was available",
            true,
        ),
    ];
    for (output, expected, headline, needs_caveat) in cases {
        for rendered in [
            render_with_config(output, &config),
            render_full_with_config(output, &config),
        ] {
            assert!(rendered.contains(expected), "{rendered}");
            // #11396: the headline states what was not examined and does
            // not open with an all-clear style "No findings".
            assert!(rendered.contains(headline), "{rendered}");
            assert!(!rendered.contains("No findings:"), "{rendered}");
            if rendered.contains("submodule pointer changes") != needs_caveat {
                return Err(format!("unexpected skipped-file caveat: {rendered}"));
            }
            assert!(
                !rendered.contains("contains no changed files"),
                "{rendered}"
            );
            assert!(
                !rendered.contains("an empty result here means"),
                "{rendered}"
            );
        }
    }
    Ok(())
}

/// #11396 negative control: only `NoScope` gets the "Nothing to check"
/// headline. A range that held changed lines but no behavior keeps the
/// established wording, so the new text is not applied to every empty result.
#[test]
fn nothing_to_check_headline_needs_no_source_examined() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind;
    let config = RiprConfig::default();
    let mut other = empty_range_output(Some("main"), AnalysisOutcomeKind::NoChangedLines, 1)?;
    // A Rust file was analyzed (comment-only edit): the established
    // headline stays.
    other.summary.changed_rust_files = 1;
    // Docs-only: a file changed but no adapter read it.
    let mut docs_only = empty_range_output(Some("main"), AnalysisOutcomeKind::NoChangedLines, 1)?;
    docs_only.summary.changed_rust_files = 0;
    for rendered in [
        render_with_config(&other, &config),
        render_full_with_config(&other, &config),
    ] {
        assert!(!rendered.contains("Nothing to check"), "{rendered}");
        assert!(
            rendered.contains("No findings: ripr checked no changed behavior."),
            "{rendered}"
        );
    }
    for rendered in [
        render_with_config(&docs_only, &config),
        render_full_with_config(&docs_only, &config),
    ] {
        assert!(
            rendered
                .contains("Nothing to check: no changed source file in a language ripr analyzes"),
            "{rendered}"
        );
        assert!(!rendered.contains("No findings:"), "{rendered}");
    }
    Ok(())
}

/// #9033 discriminators: the note stays off when files were analyzed, no
/// base names a range, or another disclosure owns the empty result
/// (unanalyzed working-tree edits, preview-language advisories, language
/// runs). Checked on both the bounded and the full render.
#[test]
fn empty_range_note_is_suppressed_when_it_would_be_untrue_or_redundant() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisOutcomeKind;
    let config = RiprConfig::default();
    let mut cases = vec![
        (
            "other outcome kind",
            empty_range_output(Some("main"), AnalysisOutcomeKind::NoChangedLines, 1)?,
        ),
        ("changed file count alone", {
            // The constructor insists NoScope has zero counts, so set the
            // count afterwards: only `changed_file_count` differs from the
            // positive case.
            let mut output = empty_range_output(Some("main"), AnalysisOutcomeKind::NoScope, 0)?;
            let outcome = output
                .analysis_outcome
                .as_mut()
                .ok_or("fixture must carry an outcome")?;
            outcome.counts.changed_file_count = 1;
            output
        }),
        ("diff file with a retained base", {
            // `--diff empty.patch --base HEAD`: the output keeps the base
            // but the loader read no Git range, so there is no provenance.
            let mut output = empty_range_output(Some("HEAD"), AnalysisOutcomeKind::NoScope, 0)?;
            output.analyzed_revisions = None;
            output
        }),
        (
            "no base",
            empty_range_output(None, AnalysisOutcomeKind::NoScope, 0)?,
        ),
    ];
    let mut unanalyzed = empty_range_output(Some("main"), AnalysisOutcomeKind::NoScope, 0)?;
    unanalyzed.unanalyzed_working_tree = true;
    cases.push(("unanalyzed working tree", unanalyzed));
    let mut advisory = empty_range_output(Some("main"), AnalysisOutcomeKind::NoScope, 0)?;
    advisory.preview_language_advisories = vec![PreviewLanguageAdvisory {
        language: "typescript".to_string(),
        file_count: 1,
        sample_paths: vec!["src/a.ts".to_string()],
        changed_paths: Vec::new(),
        javascript_file_count: 0,
        enabled: true,
        nested_packages: Vec::new(),
    }];
    cases.push(("preview advisory", advisory));
    let mut run = empty_range_output(Some("main"), AnalysisOutcomeKind::NoScope, 0)?;
    run.language_runs = vec![crate::analysis::LanguageRun {
        language: "perl".to_string(),
        status: crate::analysis::LanguageRunStatus::Failed,
        reason: Some("boom".to_string()),
    }];
    cases.push(("language run", run));
    for (label, output) in &cases {
        for rendered in [
            render_with_config(output, &config),
            render_full_with_config(output, &config),
        ] {
            assert!(
                !rendered.contains("has no analyzable changed files"),
                "{label}: {rendered}"
            );
        }
    }
    Ok(())
}

/// RIPR-SPEC-0255 (#7536): a run that loaded a `ripr.toml` names it in
/// the header, directly after `root:`; the named file is the one that
/// governed, so a different loaded file names a different path.
#[test]
fn header_names_the_loaded_config_path() {
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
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
    };
    let loaded = RiprConfig {
        source_path: Some(PathBuf::from("repo/ripr.toml")),
        ..RiprConfig::default()
    };

    let rendered = render_with_config(&output, &loaded);

    assert!(rendered.contains("root: repo\nconfig: repo/ripr.toml\n"));
}

/// #7728: the check header's root line must use the same
/// `output::path::human_path` spelling as doctor's root line, not raw
/// `Path::display`, so one session shows one spelling of the analyzed
/// root (a verbatim `\\?\`-prefixed root strips on Windows; a
/// backslash-typed root normalizes there; Unix keeps the identity).
#[test]
fn header_root_line_uses_human_path_not_raw_display() {
    let spaced_root = format!("C:{}tmp{}probe win space", '\\', '\\');
    for root_text in [
        r"\\?\C:\tmp\probe win space".to_string(),
        spaced_root,
        "repo".to_string(),
    ] {
        let root = PathBuf::from(root_text);
        let output = CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.1".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: root.clone(),
            base: Some("main".to_string()),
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
        };

        let rendered = render_header_summary(&output, &RiprConfig::default(), false, false);

        let expected = format!("root: {}\n", crate::output::path::human_path(&root));
        assert!(
            rendered.contains(&expected),
            "header must render the root through human_path: expected {expected:?} in {rendered:?}"
        );
    }
}

/// #5258: when the unanalyzed working-tree state is untracked files, the
/// note must name the real repair (staging; `git add -N` intent-to-add)
/// instead of offering `--worktree`, which never sees untracked files.
#[test]
fn untracked_only_note_names_the_staging_repair() {
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: Some("main".to_string()),
        summary: Summary::default(),
        findings: vec![],
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: true,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),
        outside_root_changes: None,

        analyzed_revisions: None,
        untracked_working_tree_source_paths: vec![
            "src/new.rs".to_string(),
            "tests/new.rs".to_string(),
            "Cargo.toml".to_string(),
            "src/other.rs".to_string(),
        ],
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        analysis_outcome: None,
        partial_scope: None,
    };

    let rendered = render(&output);

    assert!(
        rendered.contains(
            "Untracked files (src/new.rs, tests/new.rs, Cargo.toml and 1 more) are not in either diff yet"
        ),
        "{rendered}"
    );
    assert!(rendered.contains("git add <paths>"), "{rendered}");
    assert!(rendered.contains("git add -N <paths>"), "{rendered}");
    assert!(
        rendered.contains("`--worktree` adds staged and unstaged tracked edits only"),
        "{rendered}"
    );
    assert!(
        !rendered.contains("(or pass `--worktree`) to include staged and unstaged tracked edits"),
        "the tracked-only remedy must not stand in for the staging repair: {rendered}"
    );
}

/// #5398 review: named untracked paths are control-escaped for terminal
/// display, so a crafted filename cannot forge report lines or inject
/// terminal control into the note.
#[test]
fn untracked_note_escapes_control_bytes_in_named_paths() {
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: Some("main".to_string()),
        summary: Summary::default(),
        findings: vec![],
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: true,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),
        outside_root_changes: None,

        analyzed_revisions: None,
        untracked_working_tree_source_paths: vec!["src/\u{1b}[31mevil.rs".to_string()],
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        analysis_outcome: None,
        partial_scope: None,
    };

    let rendered = render(&output);

    assert!(
        rendered.contains("src/\\u{1b}[31mevil.rs"),
        "ESC must render as its escaped spelling: {rendered:?}"
    );
    assert!(
        !rendered.contains('\u{1b}'),
        "a raw control byte must not reach the terminal: {rendered:?}"
    );
}

/// #5258: the tracked-edits note keeps the `--worktree` remedy but
/// qualifies it as "tracked", matching `check --help`.
#[test]
fn tracked_only_note_qualifies_the_worktree_remedy() {
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: Some("main".to_string()),
        summary: Summary::default(),
        findings: vec![],
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: true,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),
        outside_root_changes: None,

        analyzed_revisions: None,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        analysis_outcome: None,
        partial_scope: None,
    };

    let rendered = render(&output);

    assert!(
        rendered
            .contains("drop `--committed` (or pass `--worktree`) to include staged and unstaged tracked edits (for example `ripr check --worktree`)"),
        "{rendered}"
    );
    assert!(!rendered.contains("Untracked files"), "{rendered}");
}

/// #7467: an ignored-only tree never raises the uncommitted-edits note
/// (ignored files are not uncommitted edits), but a committed-history
/// result over them must still not read as covering them: the
/// committed-history ignored note names the files and the force
/// intent-to-add repair (`git add -N` refuses ignored paths).
#[test]
fn ignored_only_committed_read_names_force_intent_to_add() {
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: Some("main".to_string()),
        summary: Summary::default(),
        findings: vec![],
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),
        outside_root_changes: None,

        analyzed_revisions: None,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: vec![
            "crates/alpha/src/ignored_gen.rs".to_string(),
            "crates/alpha/target/bgen.rs".to_string(),
        ],
        unlinked_python_tests: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        analysis_outcome: None,
        partial_scope: None,
    };

    let rendered = render(&output);

    assert!(
        rendered.contains(
            "Gitignored files (crates/alpha/src/ignored_gen.rs, crates/alpha/target/bgen.rs) are not in the committed-history diff"
        ),
        "{rendered}"
    );
    assert!(rendered.contains("git add -f -N <path>"), "{rendered}");
    assert!(rendered.contains("git add -f"), "{rendered}");
    assert!(!rendered.contains("Untracked files"), "{rendered}");
    assert!(
        !rendered.contains("uncommitted source and test changes were not analyzed"),
        "an ignored-only tree must not raise the uncommitted-edits note: {rendered}"
    );
}

/// #7467: a mixed tree names both the untracked subset (plain staging
/// repair) and the ignored subset (force intent-to-add repair) in one
/// unanalyzed-working-tree note, with the untracked sentence first so
/// the untracked-only render stays byte-identical.
#[test]
fn combined_untracked_and_ignored_note_names_both_repairs() {
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: Some("main".to_string()),
        summary: Summary::default(),
        findings: vec![],
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: true,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),
        outside_root_changes: None,

        analyzed_revisions: None,
        untracked_working_tree_source_paths: vec!["src/new.rs".to_string()],
        ignored_working_tree_source_paths: vec!["src/ignored_gen.rs".to_string()],
        unlinked_python_tests: None,
        owner_opt_outs: Vec::new(),
        suppression: None,
        analysis_outcome: None,
        partial_scope: None,
    };

    let rendered = render(&output);

    assert!(
        rendered.contains(
            "Untracked files (src/new.rs) are not in either diff yet; stage them first (`git add <paths>`"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "Gitignored files (src/ignored_gen.rs) are invisible to both; stage them first with `git add -f`"
        ),
        "{rendered}"
    );
    assert!(rendered.contains("git add -f -N <paths>"), "{rendered}");
}

/// #8165: on the bounded surface the three unknown classes share the
/// one plain word `unknown`, so the header sums them into one bucket;
/// `human-full` keeps them separate (asserted below).
#[test]
fn summary_header_keeps_the_unknown_classes_separate() {
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 9,
            findings: 9,
            infection_unknown: 3,
            propagation_unknown: 5,
            static_unknown: 1,
            ..Summary::default()
        },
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
    };

    let rendered = render(&output);

    assert!(
        rendered.contains("Summary: 9 changed behaviors checked: 9 unclear\n"),
        "bounded summary must sum the unknown classes in plain words; got:\n{rendered}"
    );
    for token in ["infection_unknown", "propagation_unknown", "static_unknown"] {
        assert!(
            !rendered.contains(token),
            "bounded summary must not leak {token}; got:\n{rendered}"
        );
    }

    let full = super::render_full_with_config(&output, &RiprConfig::default());
    assert!(
        full.contains(
            "3 infection_unknown, 5 propagation_unknown, 1 static_unknown; 9 of 9 finding(s) unsuppressed"
        ),
        "human-full must keep the unknown classes separate; got:\n{full}"
    );
}

/// #4322: per-class buckets count unsuppressed findings only, so the
/// header's unsuppressed/total denominator must disclose the suppressed
/// remainder instead of letting a reader sum mismatching counts.
#[test]
fn summary_header_unsuppressed_total_denominator_reflects_suppression() {
    use crate::output::suppressions::{CheckSuppressionOutcome, SuppressedCheckFinding};
    let mut kept = sample_finding();
    kept.id = "kept-finding".to_string();
    let mut suppressed = sample_finding();
    suppressed.id = "suppressed-finding".to_string();
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 2,
            findings: 2,
            weakly_exposed: 1,
            ..Summary::default()
        },
        findings: vec![kept, suppressed],
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        outside_root_changes: None,
        owner_opt_outs: Vec::new(),
        suppression: Some(CheckSuppressionOutcome {
            policy_path: "policy/ripr-suppressions.toml".to_string(),
            suppressed: vec![SuppressedCheckFinding {
                finding_id: "suppressed-finding".to_string(),
                selector: "src/**".to_string(),
            }],
            warnings: Vec::new(),
        }),
        analysis_outcome: None,
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    };

    let rendered = render(&output);

    assert!(
        rendered.contains("1 found, 1 suppressed by your settings"),
        "the denominator must disclose the suppressed remainder; got:\n{rendered}"
    );
}

/// #8165: the bounded header names every class in plain words (the
/// unknown classes summed); the canonical `ExposureClass` wire tokens
/// stay on `human-full`, so grepping that surface against finding lines
/// (or the spec vocabulary) still succeeds. The distinctive per-class
/// counts pin both word and position; adding a class without extending
/// the header fails here.
#[test]
fn summary_header_names_every_class_with_its_canonical_token() {
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 7,
            findings: 7,
            exposed: 1,
            weakly_exposed: 2,
            reachable_unrevealed: 3,
            no_static_path: 4,
            infection_unknown: 5,
            propagation_unknown: 6,
            static_unknown: 7,
            ..Summary::default()
        },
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
    };

    let rendered = render(&output);

    assert!(
        rendered.contains(
            "Summary: 7 changed behaviors checked: 1 appear noticed by tests, 2 partly noticed, 3 reached but not noticed, 4 no test path, 18 unclear\n"
        ),
        "bounded header must name every class in plain words; got:\n{rendered}"
    );
    // No canonical token may leak into the bounded header.
    for class in [
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
        ExposureClass::NoStaticPath,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
        ExposureClass::StaticUnknown,
    ] {
        assert!(
            !rendered.contains(class.as_str()),
            "bounded header must not carry the canonical token {}; got:\n{rendered}",
            class.as_str()
        );
    }

    let full = super::render_full_with_config(&output, &RiprConfig::default());
    assert!(full.contains(
        "Summary: 7 changed behavior(s) checked: 1 exposed, 2 weakly_exposed, 3 reachable_unrevealed, \
             4 no_static_path, 5 infection_unknown, 6 propagation_unknown, 7 static_unknown; \
             7 of 7 finding(s) unsuppressed"
    ));
    // Token-to-taxonomy binding on human-full: every canonical token
    // appears in the header, so a renamed or added class cannot
    // silently diverge.
    for class in [
        ExposureClass::Exposed,
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
        ExposureClass::NoStaticPath,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
        ExposureClass::StaticUnknown,
    ] {
        assert!(
            full.contains(class.as_str()),
            "human-full header must carry the canonical token {}; got:\n{full}",
            class.as_str()
        );
    }
}

fn partial_outcome_output(findings: Vec<Finding>) -> Result<CheckOutput, String> {
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
        AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::CombinedHunkUnsupported,
        AnalysisStage::DiffParse,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::UseTwoWayDiff,
            "Re-run against a two-way diff of the merge result.",
        )?,
    );
    let outcome = AnalysisOutcome::new(
        AnalysisOutcomeKind::PartialWithLimitations,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 2,
            finding_count: u64::try_from(findings.len()).unwrap_or(u64::MAX),
            ..AnalysisOutcomeCounts::default()
        },
        vec![limitation],
    )?;
    Ok(CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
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
        suppression: None,
        analysis_outcome: Some(outcome),
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    })
}

#[test]
fn partial_outcome_with_findings_does_not_claim_zero_findings() -> Result<(), String> {
    let rendered = render(&partial_outcome_output(vec![sample_finding()])?);
    assert!(rendered.contains("analysis incomplete"));
    assert!(
        !rendered.contains("Zero findings is not a clean result"),
        "{rendered}"
    );
    assert!(rendered.contains(
        "  The 1 finding(s) below cover only the analyzed scope; behavior outside it has no finding.\n"
    ));

    let empty = render(&partial_outcome_output(Vec::new())?);
    assert!(empty.contains("Zero findings is not a clean result"));
    assert!(!empty.contains("finding(s) below cover only"));
    Ok(())
}

/// #8165: limitation lines on the bounded surface drop their
/// parenthesized kind/stage tokens; the full surface keeps them.
#[test]
fn bounded_limitation_lines_drop_schema_tokens() -> Result<(), String> {
    let output = partial_outcome_output(vec![sample_finding()])?;
    let rendered = render(&output);
    assert!(
        rendered.contains("  Limitation: "),
        "missing limitation line:\n{rendered}"
    );
    for line in rendered.lines().filter(|line| line.contains("Limitation:")) {
        assert!(
            !line.contains(" at ") || !line.contains('('),
            "bounded limitation leaked a schema token: {line}"
        );
    }
    assert!(
        !rendered.contains("combined_hunk_unsupported at diff_parse"),
        "bounded render leaked limitation schema tokens:\n{rendered}"
    );
    let full = super::render_full_with_config(&output, &RiprConfig::default());
    assert!(
        full.contains("combined_hunk_unsupported at diff_parse"),
        "human-full must retain limitation schema tokens:\n{full}"
    );
    Ok(())
}

/// #15288: an off language's limitation folds into the named line, but a
/// limitation from an enabled adapter whose run was unavailable or
/// invalid (no file count) keeps its own pointer line.
#[test]
fn a_failed_enabled_adapter_keeps_its_own_line_beside_the_named_one() -> Result<(), String> {
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
        AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let limitation = || -> Result<AnalysisLimitation, String> {
        Ok(AnalysisLimitation::new(
            AnalysisLimitationKind::LanguageAdapterUnavailable,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::EnableLanguage,
                "Inspect the adapter result and re-run the analysis.",
            )?,
        ))
    };
    let mut off = limitation()?;
    off.affected_items = Some(1);
    let failed_run = limitation()?;
    let outcome = AnalysisOutcome::new(
        AnalysisOutcomeKind::PartialWithLimitations,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts::default(),
        vec![off, failed_run],
    )?;
    let mut output = partial_outcome_output(Vec::new())?;
    output.analysis_outcome = Some(outcome);
    output.preview_language_advisories = vec![crate::analysis::PreviewLanguageAdvisory {
        language: "python".to_string(),
        file_count: 1,
        sample_paths: vec!["over.py".to_string()],
        changed_paths: Vec::new(),
        javascript_file_count: 0,
        enabled: false,
        nested_packages: Vec::new(),
    }];

    let rendered = render(&output);
    assert_eq!(
        rendered
            .matches("  Not analyzed: 1 changed Python file, a language ripr is not set up to analyze (see the note below).\n")
            .count(),
        1,
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "  Not analyzed: changed files in a language ripr is not set up to analyze (see the note below).\n"
        ),
        "the failed run's limitation must keep its own line:\n{rendered}"
    );
    assert_eq!(rendered.matches("Not analyzed:").count(), 2, "{rendered}");
    Ok(())
}

/// #10691: a changed language with no analyzer renders one plain
/// `Not analyzed:` line on the bounded surface, without the kind/stage
/// tokens; the full surface keeps the glossed kind/stage/recovery tokens.
/// #14152: this output has no preview advisory, so no note follows and
/// the line carries the producer's recovery instead of pointing at one.
#[test]
fn bounded_adapter_unavailable_limitation_is_one_plain_pointer() -> Result<(), String> {
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
        AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let mut limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageAdapterUnavailable,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::EnableLanguage,
            "Enable the python preview adapter and re-run the analysis.",
        )?,
    );
    limitation.affected_items = Some(1);
    let outcome = AnalysisOutcome::new(
        AnalysisOutcomeKind::PartialWithLimitations,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts::default(),
        vec![limitation],
    )?;
    let mut output = partial_outcome_output(Vec::new())?;
    output.analysis_outcome = Some(outcome);

    let rendered = render(&output);
    assert!(
        rendered.contains(
            "  Not analyzed: 1 changed file(s) in a language ripr is not set up to analyze.\n  Fix: Enable the python preview adapter and re-run the analysis.\n"
        ),
        "{rendered}"
    );
    assert!(!rendered.contains("see the note below"), "{rendered}");
    for leaked in [
        "Limitation:",
        "language_adapter_unavailable",
        "enable_language",
        "language_adapter",
        "partial_with_limitations",
    ] {
        assert!(
            !rendered.contains(leaked),
            "bounded render leaked {leaked}:\n{rendered}"
        );
    }
    // Zero is a fact about what was checked, never "nothing to check":
    // the run is incomplete.
    assert!(rendered.contains("Summary: 0 changed behaviors checked\n"));
    let full = super::render_full_with_config(&output, &RiprConfig::default());
    assert!(
        full.contains("language_adapter_unavailable at language_adapter"),
        "human-full must retain the glossed tokens:\n{full}"
    );
    Ok(())
}

#[test]
fn long_gap_id_is_capped_in_the_default_view_and_short_ids_are_whole() {
    // #13660: a gap id embeds the changed expression; one huge generated
    // line must not echo ~100 KB into the report.
    let mut finding = sample_finding();
    let long = format!(
        "gap:rust:src/lib.rs:f:static_unknown:{}",
        "x+".repeat(50_000)
    );
    finding.canonical_gap = Some(crate::domain::FindingCanonicalGap {
        id: long.clone(),
        language: "rust".to_string(),
        file: "src/lib.rs".to_string(),
        owner: "f".to_string(),
        behavior_kind: "static_unknown".to_string(),
        probe_kind: "predicate".to_string(),
        normalized_discriminator: "x".to_string(),
    });
    let rendered = render(&bounded_output_with_findings(vec![finding]));
    let line = rendered
        .lines()
        .find(|line| line.contains("Gap ID (for scripts):"))
        .unwrap_or_default();
    assert!(
        line.contains("… (truncated; full id in --format json)"),
        "{line}"
    );
    assert!(line.chars().count() < 400, "{}", line.chars().count());
    assert!(!rendered.contains(&long));
    // The exhaustive per-finding card caps the same id.
    let full = super::render_full_with_config(
        &bounded_output_with_findings(vec![{
            let mut f = sample_finding();
            f.canonical_gap = Some(crate::domain::FindingCanonicalGap {
                id: long.clone(),
                language: "rust".to_string(),
                file: "src/lib.rs".to_string(),
                owner: "f".to_string(),
                behavior_kind: "static_unknown".to_string(),
                probe_kind: "predicate".to_string(),
                normalized_discriminator: "x".to_string(),
            });
            f
        }]),
        &RiprConfig::default(),
    );
    assert!(full.contains("gap id (for scripts): "), "{}", full.len());
    assert!(!full.contains(&long));
    assert!(full.len() < 20_000, "{}", full.len());
    let short = "gap:rust:src/lib.rs:f:predicate_boundary:predicate:a==1";
    assert_eq!(super::cap_rendered_identity(short), short);
}

/// #10691: the default view carries no internal noun from the issue's
/// list, on a propagation-unknown finding whose producer prose names an
/// "observable sink"; `human-full` keeps the stable tokens, glossed, and
/// leads stop reasons with the sentence.
#[test]
fn plain_language_default_and_glossed_human_full() {
    let mut finding = sample_finding();
    finding.class = ExposureClass::PropagationUnknown;
    finding.ripr.propagate = stage(
        StageState::Unknown,
        Confidence::Low,
        "Propagation is not statically obvious from syntax-first analysis",
    );
    finding.missing =
        vec!["No clear propagation path from changed behavior to an observable sink".to_string()];
    finding.activation.missing_discriminators = Vec::new();
    finding.canonical_gap = Some(crate::domain::FindingCanonicalGap {
        id: "gap:rust:src/lib.rs:f:predicate_boundary:predicate:a==1".to_string(),
        language: "rust".to_string(),
        file: "src/lib.rs".to_string(),
        owner: "f".to_string(),
        behavior_kind: "predicate_boundary".to_string(),
        probe_kind: "predicate".to_string(),
        normalized_discriminator: "a==1".to_string(),
    });
    let output = bounded_output_with_findings(vec![finding.clone()]);
    // The `ripr explain <finding id>` drill-in commands carry the stable
    // `probe:` finding id as data (JSON and selectors key on it); every
    // other line is renderer-controlled prose.
    let bounded = render(&output)
        .lines()
        .filter(|line| !line.trim_start().starts_with("ripr "))
        .collect::<Vec<_>>()
        .join("\n");
    for internal in [
        "probe",
        "Probe",
        "Canonical gap",
        "canonical gap",
        "observable sink",
        "unsuppressed",
        "Missing discriminator",
        "static analysis",
    ] {
        assert!(
            !bounded.contains(internal),
            "default view leaked `{internal}`:\n{bounded}"
        );
    }
    assert!(
        bounded.contains("  Gap ID (for scripts): gap:rust:"),
        "{bounded}"
    );
    assert!(
        bounded.contains("ripr could not follow the changed value to something a test can check"),
        "{bounded}"
    );

    let full = super::render_full_with_config(&output, &RiprConfig::default());
    assert!(full.contains("\nChange type\n  a condition or comparison changed\n"));
    assert!(full.contains("  family: predicate\n"));
    assert!(full.contains("\nTerms: exposed = "), "{full}");
    assert!(!full.contains("observable sink"), "{full}");
    let reason = crate::domain::StopReason::PropagationEvidenceUnknown;
    assert!(
        full.contains(&format!(
            "  - {} ({})\n",
            reason.describe(),
            reason.as_str()
        )),
        "stop reason must lead with the sentence, token second:\n{full}"
    );
}

/// #8165: every class plain label is prose, never a snake_case wire
/// token, so a future class cannot silently leak its token into the
/// bounded summary. `exposed` legitimately reuses its single plain
/// word.
#[test]
fn every_class_plain_label_is_prose_not_a_wire_token() {
    for class in [
        ExposureClass::Exposed,
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
        ExposureClass::NoStaticPath,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
        ExposureClass::StaticUnknown,
    ] {
        assert!(
            !class.plain_label().contains('_'),
            "plain label for {class:?} is not plain: {}",
            class.plain_label()
        );
        if class.plain_label() == class.as_str() {
            assert!(
                !class.as_str().contains('_'),
                "{class:?} reuses a snake_case token as its plain label"
            );
        }
    }
}

// #4952: the EOL-only churn disclosure is a churn-shape note, not an
// incompleteness, so a complete run carrying it renders the limitation
// without the incomplete-scope hedges.
fn eol_only_outcome_output(findings: Vec<Finding>) -> Result<CheckOutput, String> {
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
        AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::EolOnlyChurn,
        AnalysisStage::DiffParse,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::Retry,
            "Normalize line endings and re-run the analysis.",
        )?,
    )
    .with_affected_items(1)?
    .with_detail(
        "1 file(s) changed only in line endings; probes treat text as unchanged: src/lib.rs",
    )?;
    let outcome = AnalysisOutcome::new(
        if findings.is_empty() {
            AnalysisOutcomeKind::CompleteNoFindings
        } else {
            AnalysisOutcomeKind::CompleteWithFindings
        },
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 2,
            // CompleteNoFindings requires a probe or candidate subject.
            candidate_line_count: if findings.is_empty() { 1 } else { 0 },
            finding_count: u64::try_from(findings.len()).unwrap_or(u64::MAX),
            ..AnalysisOutcomeCounts::default()
        },
        vec![limitation],
    )?;
    Ok(CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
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
        suppression: None,
        analysis_outcome: Some(outcome),
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    })
}

/// #20297: a limitation that names a file stands above a project-wide count.
#[test]
fn a_limitation_that_names_a_file_prints_first() -> Result<(), String> {
    let mut output = eol_only_outcome_output(vec![sample_finding()])?;
    let outcome = output.analysis_outcome.as_mut().ok_or("no outcome")?;
    let wide = outcome
        .limitations
        .first()
        .cloned()
        .ok_or("no limitation")?;
    let named = wide.clone().with_path("src/debouncer.ts")?;
    outcome.limitations = vec![wide, named];
    let rendered = render(&output);
    let lines: Vec<bool> = rendered
        .lines()
        .filter(|line| line.starts_with("  Limitation: "))
        .map(|line| line.contains("; file: src/debouncer.ts"))
        .collect();
    assert_eq!(lines, [true, false], "{rendered}");
    Ok(())
}

#[test]
fn eol_only_disclosure_renders_without_the_incomplete_scope_hedges() -> Result<(), String> {
    let rendered = render(&eol_only_outcome_output(vec![sample_finding()])?);
    assert!(rendered.contains("analysis complete"), "{rendered}");
    assert!(
        rendered.contains(
            "Limitation: some files changed only in line endings during parsing the diff"
        ),
        "{rendered}"
    );
    assert!(rendered.contains("affected items: 1"), "{rendered}");
    // A disclosure does not scope the analysis down: no incomplete-scope
    // hedge may accompany it.
    assert!(
        !rendered.contains("finding(s) below cover only"),
        "{rendered}"
    );
    assert!(
        !rendered.contains("Zero findings is not a clean result"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn eol_only_disclosure_with_zero_findings_does_not_claim_incomplete_scope() -> Result<(), String> {
    let rendered = render(&eol_only_outcome_output(Vec::new())?);
    assert!(
        !rendered.contains("Zero findings is not a clean result"),
        "{rendered}"
    );
    assert!(
        rendered.contains("some files changed only in line endings"),
        "{rendered}"
    );
    assert!(!rendered.contains("eol_only_churn"), "{rendered}");
    Ok(())
}

/// #10698: a gap-bound start whose analyzed tree has uncommitted
/// production edits prints the commit step before the start (which the
/// before phase refuses on a dirty tree); a clean tree prints it bare.
#[test]
fn gap_bound_start_names_the_commit_first_on_a_dirty_tree() {
    let finding = sample_finding();
    let finding_id = finding.id.clone();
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
            findings: 1,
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
    };
    let config = crate::config::RiprConfig::default();
    let render_with = |uncommitted: Vec<String>| {
        let navigation = crate::app::FindingDrillIn::Commands(
            crate::app::FindingNavigation::legacy().with_repair_route_outcome(
                crate::app::CheckRepairRoute::GapRoute(crate::app::GapRepairRoute {
                    finding_id: finding_id.clone(),
                    gap_id: "gap:python:pricing.py:discount".to_string(),
                    base: "HEAD".to_string(),
                    uncommitted_files: uncommitted,
                }),
            ),
        );
        super::render_bounded_with_config_and_navigation(
            &output,
            &config,
            Some(&navigation),
            crate::app::CheckDiffProvenance::CommittedHistory,
        )
    };
    let start =
        "ripr agent repair --gap-id gap:python:pricing.py:discount --base HEAD --phase before";

    let dirty = render_with(vec!["pricing.py".to_string()]);
    let commit_at =
        dirty.find("git -C . --literal-pathspecs commit -m \"<message>\" -- pricing.py");
    let start_at = dirty.find(start);
    assert!(
        matches!((commit_at, start_at), (Some(commit), Some(start)) if commit < start),
        "the commit step must precede the start:\n{dirty}"
    );
    assert!(
        dirty.contains("Commit your production change first"),
        "{dirty}"
    );

    // #10709: this Rust finding is not a Python/TypeScript preview gap, so
    // its Safe next action does not name the start and nothing is labelled
    // recommended; the start keeps its plain "Then start the repair:".
    assert!(dirty.contains("Then start the repair:"), "{dirty}");
    assert!(!dirty.contains("Recommended"), "{dirty}");

    let clean = render_with(Vec::new());
    assert!(clean.contains(start), "{clean}");
    assert!(!clean.contains("git commit"), "{clean}");
    assert!(!clean.contains("Recommended"), "{clean}");
}

/// #10709: when `Next` prints a gap-bound start, the Safe next action
/// names that same start as the recommended route and the by-hand edit as
/// the single alternative; with no route (the validator or the run refused
/// it) the line keeps the by-hand route alone and recommends nothing.
#[test]
fn safe_next_action_and_next_block_name_one_recommended_route() {
    let finding = typescript_preview_finding(true);
    let finding_id = finding.id.clone();
    let output = single_finding_output(finding);
    let config = crate::config::RiprConfig::default();
    let with_route = {
        let navigation = crate::app::FindingDrillIn::Commands(
            crate::app::FindingNavigation::legacy().with_repair_route_outcome(
                crate::app::CheckRepairRoute::GapRoute(crate::app::GapRepairRoute {
                    finding_id,
                    gap_id: "gap:typescript:typescript_preview:abcd1234".to_string(),
                    base: "HEAD~1".to_string(),
                    uncommitted_files: Vec::new(),
                }),
            ),
        );
        super::render_bounded_with_config_and_navigation(
            &output,
            &config,
            Some(&navigation),
            crate::app::CheckDiffProvenance::CommittedHistory,
        )
    };
    assert!(
        with_route.contains(
            "the repair packet is complete. Recommended: start the repair with the `ripr agent repair` command under Next; alternative, by hand: in `tests/discount.test.ts`,"
        ),
        "{with_route}"
    );
    // `--base` is quoted for the host shell (single quotes on Unix,
    // double quotes on the Windows console).
    let base = crate::agent::loop_commands::shell_arg("HEAD~1");
    #[cfg(unix)]
    assert_eq!(base, "'HEAD~1'");
    assert!(
        with_route.contains(&format!(
            "Recommended follow-through (start the repair):\n  ripr agent repair --gap-id gap:typescript:typescript_preview:abcd1234 --base {base} --phase before"
        )),
        "{with_route}"
    );
    assert_eq!(with_route.matches("Recommended").count(), 2, "{with_route}");

    // Negative: a route beside a packet the validator did not complete
    // recommends nothing, in either place.
    let blocked = typescript_preview_finding(false);
    let blocked_id = blocked.id.clone();
    let blocked_output = single_finding_output(blocked);
    let navigation = crate::app::FindingDrillIn::Commands(
        crate::app::FindingNavigation::legacy().with_repair_route_outcome(
            crate::app::CheckRepairRoute::GapRoute(crate::app::GapRepairRoute {
                finding_id: blocked_id,
                gap_id: "gap:typescript:typescript_preview:abcd1234".to_string(),
                base: "HEAD~1".to_string(),
                uncommitted_files: Vec::new(),
            }),
        ),
    );
    let blocked_rendered = super::render_bounded_with_config_and_navigation(
        &blocked_output,
        &config,
        Some(&navigation),
        crate::app::CheckDiffProvenance::CommittedHistory,
    );
    assert!(
        !blocked_rendered.contains("Recommended"),
        "{blocked_rendered}"
    );

    // Negative: no gap route means no recommendation anywhere.
    let without_route = render(&output);
    assert!(!without_route.contains("Recommended"), "{without_route}");
    assert!(
        without_route.contains("the repair packet is complete: in `tests/discount.test.ts`"),
        "{without_route}"
    );
}

#[test]
fn bounded_human_output_suggests_explain_and_context_for_top_finding() {
    let finding = sample_finding();
    let finding_id = finding.id.clone();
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
            findings: 1,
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
    };

    let rendered = render(&output);

    assert!(rendered.contains("Next: drill into the top finding:"));
    assert!(rendered.contains(&format!(
        "  (finding id, for explain/context)\n  ripr explain {finding_id}\n  ripr context --at {finding_id}\n"
    )));
    // #8166 Slice C: without a producer-established repair route, the
    // drill-down offers no repair line.
    assert!(!rendered.contains("ripr repair"), "{rendered}");
}

/// #8166 Slice C: a repair route established for the top finding prints
/// `ripr repair <seam-id>` in the bounded drill-down, naming the seam
/// identity the repair resolver accepts — never the `probe:` finding
/// ID. A route bound to another finding, and the human-full form, print
/// no repair line.
#[test]
fn bounded_human_output_prints_repair_only_for_the_routed_top_finding() {
    let finding = sample_finding();
    let finding_id = finding.id.clone();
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
            findings: 1,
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
    };
    let config = crate::config::RiprConfig::default();
    let routed = crate::app::FindingDrillIn::Commands(
        crate::app::FindingNavigation::legacy().with_repair_route_outcome(
            crate::app::CheckRepairRoute::Route(crate::app::RepairRoute {
                finding_id: finding_id.clone(),
                seam_id: "67fc764ba37d77bd".to_string(),
                uncommitted_target: None,
                uncommitted_files: Vec::new(),
            }),
        ),
    );
    let rendered = super::render_bounded_with_config_and_navigation(
        &output,
        &config,
        Some(&routed),
        crate::app::CheckDiffProvenance::CommittedHistory,
    );
    // #12431: each bare command line carries the consumer label naming its
    // id domain, printed as a sub-header above the group so the runnable
    // command bytes stay identical (line-copy and last-token parsing keep
    // working) and the label never migrates onto another domain's line.
    assert!(
        rendered.contains(
            "Next: drill into the top finding:\n  (finding id, for explain/context)\n  ripr explain probe:sample.rs:7:predicate\n  ripr context --at probe:sample.rs:7:predicate\n  (spot id, for repair)\n  ripr repair 67fc764ba37d77bd\n"
        ),
        "the eligible top finding must print labeled drill-in and repair lines:\n{rendered}"
    );
    assert!(
        !rendered.contains("ripr repair probe:"),
        "the repair line must never name the finding ID:\n{rendered}"
    );
    // Negative control (#12431): the labels must not migrate lines. The
    // repair line carries only the spot-id label; the explain/context
    // lines carry only the finding-id label.
    for repair_line in rendered
        .lines()
        .filter(|line| line.contains("ripr repair "))
    {
        assert!(
            !repair_line.contains("finding id"),
            "the repair line must not carry the finding-id label: {repair_line}"
        );
        assert!(
            repair_line
                .trim_end()
                .ends_with("ripr repair 67fc764ba37d77bd"),
            "the repair command bytes must stay bare line-final: {repair_line}"
        );
    }
    for drill_line in rendered
        .lines()
        .filter(|line| line.contains("ripr explain ") || line.contains("ripr context --at "))
    {
        assert!(
            !drill_line.contains("spot id"),
            "an explain/context line must not carry the spot-id label: {drill_line}"
        );
        assert!(
            drill_line.trim_end().ends_with("predicate"),
            "drill-in command bytes must stay bare line-final: {drill_line}"
        );
    }

    let other = crate::app::FindingDrillIn::Commands(
        crate::app::FindingNavigation::legacy().with_repair_route_outcome(
            crate::app::CheckRepairRoute::Route(crate::app::RepairRoute {
                finding_id: "probe:other".to_string(),
                seam_id: "67fc764ba37d77bd".to_string(),
                uncommitted_target: None,
                uncommitted_files: Vec::new(),
            }),
        ),
    );
    let rendered_other = super::render_bounded_with_config_and_navigation(
        &output,
        &config,
        Some(&other),
        crate::app::CheckDiffProvenance::CommittedHistory,
    );
    assert!(
        !rendered_other.contains("ripr repair"),
        "a route for another finding must print no repair line:\n{rendered_other}"
    );

    let full = super::render_full_with_config_and_navigation(&output, &config, Some(&routed));
    assert!(
        !full.contains("ripr repair"),
        "human-full keeps its existing drill-in contract:\n{full}"
    );

    // A route whose production-file target has uncommitted changes would
    // be refused by `ripr repair`; the screen states the requirement and
    // never lists the command as a bare runnable action.
    let held = crate::app::FindingDrillIn::Commands(
        crate::app::FindingNavigation::legacy().with_repair_route_outcome(
            crate::app::CheckRepairRoute::Route(crate::app::RepairRoute {
                finding_id: finding_id.clone(),
                seam_id: "67fc764ba37d77bd".to_string(),
                uncommitted_target: Some("src/lib.rs".to_string()),
                uncommitted_files: Vec::new(),
            }),
        ),
    );
    let rendered_held = super::render_bounded_with_config_and_navigation(
        &output,
        &config,
        Some(&held),
        crate::app::CheckDiffProvenance::CommittedHistory,
    );
    assert!(
        rendered_held.contains("Repair start (needs a committed `src/lib.rs`;")
            && rendered_held.contains("commit or stash it first"),
        "a dirty inline target must state the commit-or-stash requirement:\n{rendered_held}"
    );
    assert!(
        !rendered_held.contains("test route below"),
        "no stub is rendered here, so the test route must not be named:\n{rendered_held}"
    );
    assert!(
        !rendered_held.contains("\n  ripr repair 67fc764ba37d77bd\n"),
        "a refused start must not be a bare runnable line:\n{rendered_held}"
    );
}

/// A Python preview finding; `carded` controls whether the Python repair
/// card authority (`python_repair_card`) can build a card for it.
fn python_preview_finding(line: usize, carded: bool) -> Finding {
    let mut finding = sample_finding();
    finding.id = format!("probe:pricing___init__.py:python_preview:{line}");
    finding.probe.location = SourceLocation::new("pricing/__init__.py", line, 5);
    finding.language = Some(LanguageId::Python);
    finding.language_status = Some(LanguageStatus::Preview);
    finding.confidence = 0.4;
    finding.canonical_gap = Some(FindingCanonicalGap {
        id: format!("gap:python:pricing/__init__.py:owner{line}:predicate_boundary:predicate:x"),
        language: "python".to_string(),
        file: "pricing/__init__.py".to_string(),
        owner: format!("owner{line}"),
        behavior_kind: "predicate_boundary".to_string(),
        probe_kind: "predicate".to_string(),
        normalized_discriminator: "x".to_string(),
    });
    if carded {
        finding.evidence = vec![
            "suggested_test_file: tests/test_pricing.py".to_string(),
            "suggested_test_name: test_small_order_pays_shipping".to_string(),
            "suggested_verify_command: pytest tests/test_pricing.py::test_small_order_pays_shipping".to_string(),
            "suggested_verify_command_confidence: high".to_string(),
        ];
        finding.related_tests = vec![RelatedTest {
            name: "test_small_order_pays_shipping".to_string(),
            file: PathBuf::from("tests/test_pricing.py"),
            line: 7,
            oracle: Some("assert shipping_fee(5)".to_string()),
            oracle_kind: OracleKind::SmokeOnly,
            oracle_strength: OracleStrength::Smoke,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }];
    } else {
        finding.activation.missing_discriminators.clear();
    }
    finding
}

#[test]
fn python_missing_input_drives_why_and_card_without_losing_the_exception_matcher()
-> Result<(), String> {
    let mut finding = python_preview_finding(1, true);
    finding.probe.family = ProbeFamily::ErrorPath;
    finding.ripr.reveal.discriminate.state = StageState::Weak;
    finding.ripr.infect.summary = "No related test input enters the branch `b == 0`.".into();
    let input = "an input where `b == 0`";
    let action = "Add a test case with an input where `b == 0` and check the exception message.";
    finding.recommended_next_step = Some(action.into());
    let exception = MissingDiscriminatorFact::equality_spelled(
        "raises ValueError matching \"nope\"".into(),
        "The changed raise has a different message.".into(),
        None,
    );
    finding.activation.missing_discriminators = vec![exception];
    let card = crate::output::python_repair_card::python_repair_card;
    let why = super::sections::why_class_line;
    let unmarked = card(&finding).ok_or("expected an ordinary exception card")?;
    assert!(
        unmarked
            .recommended_test_shape
            .contains("exception assertion")
    );
    assert_eq!(
        why(&finding),
        Some(format!(
            "Why weak: {}",
            crate::output::gap_vocabulary::MISSING_DISCRIMINATOR_SENTENCE
        ))
    );

    finding
        .evidence
        .push(format!("missing_activation_input: {input}"));
    finding.activation.missing_discriminators.insert(
        0,
        MissingDiscriminatorFact::equality_spelled(
            input.into(),
            "The observed call passes b=2.".into(),
            None,
        ),
    );
    let marked = card(&finding).ok_or("expected a card for the unentered raise")?;
    assert_eq!(marked.missing_discriminator, input);
    assert_eq!(marked.recommended_test_shape, action);
    assert_eq!(
        marked.suggested_assertion,
        "with pytest.raises(ValueError, match=\"nope\"): ..."
    );
    assert_eq!(
        why(&finding).as_deref(),
        Some("Why weak: No related test input enters the branch `b == 0`")
    );
    Ok(())
}

#[test]
fn nested_windows_pytest_adds_a_project_route_and_retains_the_generic_command() -> Result<(), String>
{
    use crate::output::python_repair_card::{ProjectPytestRoute, python_repair_card_json_value};
    let mut finding = python_preview_finding(1, true);
    let cwd = "Team's service";
    let file = format!("{cwd}/tests/test_pricing.py");
    let name = finding.related_tests[0].name.clone();
    let node = format!("{file}::{name}");
    let raw = crate::domain::python_pytest_verify_display_for("python", &file, &name, true)
        .ok_or("no root command")?;
    finding.related_tests[0].file = PathBuf::from(&file);
    finding.evidence.retain(|line| {
        !(line.starts_with("suggested_test_file: ")
            || line.starts_with("suggested_verify_command: "))
    });
    finding.evidence.extend([
        format!("suggested_test_file: {file}"),
        format!("suggested_test_node_id: {node}"),
        format!("suggested_verify_command: {raw}"),
        format!("{}{cwd}", crate::domain::WINDOWS_PYTEST_PROJECT_CWD),
    ]);
    let card = crate::output::python_repair_card::python_repair_card(&finding).ok_or("no card")?;
    let json = python_repair_card_json_value(&card);
    assert_eq!(json["verify"]["command"], raw);
    assert!(json["verify"].get("cwd").is_none());
    let project = &json["verify"]["project"];
    assert_eq!(project["cwd"], cwd);
    assert_eq!(project["program"], "python");
    assert_eq!(
        project["args"],
        serde_json::json!(["-m", "pytest", format!("tests/test_pricing.py::{name}")])
    );
    assert!(project["shells"]["powershell"].as_str().is_some());
    assert!(project["shells"]["bash"].as_str().is_some());

    // Duplicate evidence cannot replace the canonical selector by matching a prefix.
    finding
        .evidence
        .push("suggested_verify_command: python -m pytest tests/test_other.py::test_other".into());
    assert!(ProjectPytestRoute::from_finding(&finding).is_none());
    Ok(())
}

#[test]
fn conflicting_python_verify_metadata_is_not_rendered_as_a_command() {
    let mut finding = python_preview_finding(1, true);
    finding
        .evidence
        .retain(|entry| !entry.starts_with("suggested_verify_command: "));
    finding.evidence.push(
        "suggested_test_node_id: tests/test_pricing.py::test_small_order_pays_shipping".to_string(),
    );
    finding.evidence.push(
        "suggested_verify_command: python -m pytest tests/test_pricing.py::test_other".to_string(),
    );
    let text = super::sections::render_finding_digest_with_config(
        &finding,
        &RiprConfig::default(),
        Path::new("/tmp/selected"),
        &[],
    );
    assert!(text.contains("no verified command"), "{text}");
    assert!(!text.contains("python -m pytest"), "{text}");
}

#[test]
fn coherent_class_and_unittest_suggestions_remain_manual() {
    let mut finding = python_preview_finding(1, true);
    finding
        .evidence
        .retain(|entry| !entry.starts_with("suggested_verify_command: "));
    finding.evidence.push("suggested_test_line: 7".to_string());
    finding.evidence.push(
        "suggested_test_qualified_name: TestPricing.test_small_order_pays_shipping".to_string(),
    );
    finding.evidence.push("suggested_test_node_id: tests/test_pricing.py::TestPricing::test_small_order_pays_shipping".to_string());
    finding.evidence.push("suggested_verify_command: python -m pytest tests/test_pricing.py::TestPricing::test_small_order_pays_shipping".to_string());
    let render = |f: &Finding| {
        super::sections::render_finding_digest_with_config(
            f,
            &RiprConfig::default(),
            Path::new("/tmp/selected"),
            &[],
        )
    };
    let text = render(&finding);
    assert!(
        text.contains("Suggested command (unverified; inspect and run from the selected root)"),
        "{text}"
    );
    let mut wrong_class = finding.clone();
    for entry in &mut wrong_class.evidence {
        if entry.starts_with("suggested_test_node_id: ")
            || entry.starts_with("suggested_verify_command: ")
        {
            *entry = entry.replace("TestPricing", "TestOther");
        }
    }
    let text = render(&wrong_class);
    assert!(
        text.contains("no verified command") && !text.contains("python -m pytest"),
        "{text}"
    );
    let mut injected = finding.clone();
    for entry in &mut injected.evidence {
        *entry = entry.replace("TestPricing", "$(touch /tmp/injected)");
    }
    let text = render(&injected);
    assert!(
        text.contains("no verified command") && !text.contains("python -m pytest"),
        "{text}"
    );
    finding.evidence.retain(|entry| {
        !entry.starts_with("suggested_test_node_id: ")
            && !entry.starts_with("suggested_verify_command: ")
    });
    finding.evidence.push("suggested_verify_command: python -m unittest tests.test_pricing.TestPricing.test_small_order_pays_shipping".to_string());
    let text = render(&finding);
    assert!(text.contains("Suggested command (unverified; inspect and run from the selected root): python -m unittest"), "{text}");
    finding
        .evidence
        .retain(|entry| !entry.starts_with("suggested_verify_command: "));
    finding.evidence.push(
        "suggested_verify_command: python -m unittest wrong.module.test_small_order_pays_shipping"
            .to_string(),
    );
    let text = render(&finding);
    assert!(
        text.contains("no verified command") && !text.contains("python -m unittest"),
        "{text}"
    );
    finding
        .evidence
        .retain(|entry| !entry.starts_with("suggested_verify_command: "));
    finding.evidence.push("suggested_verify_command: python -m unittest wrong; touch /tmp/injected #.test_small_order_pays_shipping".to_string());
    let text = render(&finding);
    assert!(
        text.contains("no verified command") && !text.contains("python -m unittest"),
        "{text}"
    );
}

/// #5531: the same carded finding stamped as repo-scoped gets no repair
/// card (no repo-mode Python repair_routing cell); unstamped keeps it.
#[test]
fn repo_scoped_python_finding_gets_no_repair_card() {
    let carded = python_preview_finding(11, true);
    assert!(crate::output::python_repair_card::python_repair_card(&carded).is_some());
    let mut repo = carded.clone();
    repo.mark_repo_scoped();
    assert!(crate::output::python_repair_card::python_repair_card(&repo).is_none());
}

/// #5531 negative experiments: typed `Repo` scope without the evidence
/// line, and a legacy evidence line on a typed `Diff` finding, both get no
/// repair card.
#[test]
fn typed_scope_is_authority_for_python_repair_card() {
    let carded = python_preview_finding(11, true);
    let mut typed_only = carded.clone();
    typed_only.analysis_scope = crate::domain::AnalysisScope::Repo;
    assert!(crate::output::python_repair_card::python_repair_card(&typed_only).is_none());
    let mut legacy = carded.clone();
    legacy
        .evidence
        .push(ripr_contract::domain::language_capability::REPO_SCOPE_EVIDENCE_LINE.to_string());
    assert!(crate::output::python_repair_card::python_repair_card(&legacy).is_none());
    assert!(crate::output::python_repair_card::python_repair_card(&carded).is_some());
}

/// #7587: a deleted or moved Python line is base-side evidence and names
/// a line the candidate no longer has, so it gets no repair card, while
/// the same finding on the candidate side keeps its card.
#[test]
fn base_side_python_finding_gets_no_repair_card() {
    let carded = python_preview_finding(11, true);
    assert!(crate::output::python_repair_card::python_repair_card(&carded).is_some());
    for currentness in [
        crate::domain::SourceCurrentness::BaseDeleted,
        crate::domain::SourceCurrentness::MovedOrRenamed,
    ] {
        let mut base_side = carded.clone();
        base_side.source_currentness = currentness;
        assert!(
            crate::output::python_repair_card::python_repair_card(&base_side).is_none(),
            "{currentness:?}"
        );
    }
}

/// #7587 review: without a card the full render falls back to the
/// placement evidence, which a base-side finding must not reach either.
#[test]
fn base_side_python_finding_gets_no_repair_placement() {
    let mut base_side = python_preview_finding(11, true);
    base_side.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    assert!(crate::output::python_repair_card::python_repair_card(&base_side).is_none());
    let rendered = render_finding(&base_side);
    assert!(!rendered.contains("Repair placement"), "{rendered}");
    assert!(!rendered.contains("suggested file:"), "{rendered}");
}

/// #9004: base-side evidence is not a candidate edit target, so the full
/// render must not print it at warning severity; a candidate-current
/// finding keeps its configured warning.
#[test]
fn base_side_finding_renders_at_note_severity() {
    let current = sample_finding();
    let location = current.probe.location.file.display().to_string();
    let rendered_current = render_finding(&current);
    assert!(rendered_current.contains(&format!("WARNING {location}:7")));

    for currentness in [
        crate::domain::SourceCurrentness::BaseDeleted,
        crate::domain::SourceCurrentness::MovedOrRenamed,
    ] {
        let mut base_side = current.clone();
        base_side.source_currentness = currentness;
        let rendered = render_finding(&base_side);
        assert!(
            rendered.contains(&format!("NOTE {location}:7")),
            "{rendered}"
        );
        assert!(!rendered.contains("WARNING"), "{rendered}");
        assert!(!rendered.contains("(warning,"), "{rendered}");
    }
}

/// #9004: the bounded digest path shares the same display rule, and a
/// configured `off` or `info` severity is passed through unchanged for
/// base-side evidence (only `warning` is softened to `note`).
#[test]
fn base_side_digest_and_configured_severity_passthrough() {
    use crate::config::ConfigSeverity;
    let current = sample_finding();
    let mut base_side = current.clone();
    base_side.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    let digest = |finding: &Finding, config: &crate::config::RiprConfig| {
        super::sections::render_finding_digest_with_config(finding, config, Path::new("."), &[])
    };
    let default = crate::config::RiprConfig::default();
    assert!(digest(&current, &default).contains("severity: warning,"));
    let softened = digest(&base_side, &default);
    assert!(softened.contains("severity: note,"), "{softened}");
    assert!(!softened.contains("severity: warning"), "{softened}");

    for (configured, expected) in [(ConfigSeverity::Off, "off"), (ConfigSeverity::Info, "info")] {
        let mut config = crate::config::RiprConfig::default();
        config.severity.findings.weakly_exposed = configured;
        let rendered = digest(&base_side, &config);
        assert!(
            rendered.contains(&format!("severity: {expected},")),
            "{rendered}"
        );
        let full = super::render_finding_with_config(
            &base_side,
            &config,
            Path::new("."),
            super::JsonPointerWording::CheckFlag,
        );
        assert!(full.contains(&format!("({expected}, confidence")), "{full}");
    }
}

/// #15336: a reached-class finding whose reach the evidence does not
/// establish renders `note`, not a configured `warning`, on the digest,
/// the full render and the `explain` render; reach `yes` keeps `warning`,
/// and a configured `off` passes through.
#[test]
fn unconfirmed_reach_finding_renders_at_note_severity() {
    use crate::config::ConfigSeverity;
    let confirmed = sample_finding();
    assert_eq!(
        confirmed.ripr.reach.state,
        StageState::Yes,
        "fixture subject"
    );
    let default = RiprConfig::default();
    let digest = |finding: &Finding, config: &RiprConfig| {
        super::sections::render_finding_digest_with_config(finding, config, Path::new("."), &[])
    };
    let explain = |finding: &Finding| {
        super::render_finding_with_context_command(
            finding,
            &default,
            "ripr context --finding x",
            Path::new("."),
        )
    };
    assert!(digest(&confirmed, &default).contains("severity: warning,"));
    assert!(render_finding(&confirmed).starts_with("WARNING "));
    assert!(explain(&confirmed).starts_with("WARNING "));
    for class in [
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
    ] {
        let mut unconfirmed = confirmed.clone();
        unconfirmed.class = class.clone();
        unconfirmed.ripr.reach = stage(
            StageState::Weak,
            Confidence::Low,
            "No test is seen calling sample; tests share only a name token",
        );
        assert!(super::sections::reach_claim_is_unsupported(
            &unconfirmed.class,
            &unconfirmed.ripr
        ));
        let rendered = digest(&unconfirmed, &default);
        assert!(
            rendered.contains("severity: note,"),
            "{class:?}: {rendered}"
        );
        assert!(
            !rendered.contains("severity: warning"),
            "{class:?}: {rendered}"
        );
        let full = render_finding(&unconfirmed);
        assert!(full.starts_with("NOTE "), "{class:?}: {full}");
        let explained = explain(&unconfirmed);
        assert!(explained.starts_with("NOTE "), "{class:?}: {explained}");
        // Only a configured `warning` is downgraded; every other
        // configured severity passes through.
        for (configured, word) in [
            (ConfigSeverity::Off, "off"),
            (ConfigSeverity::Info, "info"),
            (ConfigSeverity::Note, "note"),
        ] {
            let mut config = RiprConfig::default();
            config.severity.findings.weakly_exposed = configured;
            config.severity.findings.reachable_unrevealed = configured;
            assert!(
                digest(&unconfirmed, &config).contains(&format!("severity: {word},")),
                "{class:?} {word}"
            );
        }
        // Reach `yes` in the same class keeps `warning`.
        let mut confirmed_same_class = confirmed.clone();
        confirmed_same_class.class = class.clone();
        assert!(
            digest(&confirmed_same_class, &default).contains("severity: warning,"),
            "{class:?}"
        );
        // Callee-only reach disclaims owner invocation even when its
        // state reads `yes`, so it is downgraded too (#7003).
        let mut callee_only = confirmed_same_class.clone();
        callee_only.ripr.reach = stage(
            StageState::Yes,
            Confidence::Low,
            &format!("{CALLEE_ONLY_REACH_PREFIX}: observes_callee_outcome"),
        );
        assert!(
            digest(&callee_only, &default).contains("severity: note,"),
            "{class:?}"
        );
    }
    // Classes outside the two reached buckets are untouched by the rule.
    let mut exposed = confirmed.clone();
    exposed.class = ExposureClass::Exposed;
    exposed.ripr.reach = stage(StageState::Weak, Confidence::Low, "weak");
    assert!(!super::sections::reach_claim_is_unsupported(
        &exposed.class,
        &exposed.ripr
    ));
}

/// #19531: a weak finding the TypeScript producer marked strong-but-untied
/// renders `note`, not a configured `warning`; the same marker on any other
/// class is ignored, an unmarked weak finding keeps `warning`, and a
/// configured `off` passes through.
#[test]
fn untied_strong_oracle_finding_renders_at_note_severity() {
    use crate::config::ConfigSeverity;
    let default = RiprConfig::default();
    let digest = |finding: &Finding, config: &RiprConfig| {
        super::sections::render_finding_digest_with_config(finding, config, Path::new("."), &[])
    };
    let mut plain = sample_finding();
    plain.class = ExposureClass::WeaklyExposed;
    assert_eq!(plain.ripr.reach.state, StageState::Yes, "fixture subject");
    assert!(digest(&plain, &default).contains("severity: warning,"));

    for reason in ["line_shape_unrecognised", "boundary_unwitnessed"] {
        let mut untied = plain.clone();
        untied.evidence.push(format!(
            "{}{reason}",
            crate::domain::UNTIED_STRONG_ORACLE_PREFIX
        ));
        let rendered = digest(&untied, &default);
        assert!(rendered.contains("severity: note,"), "{reason}: {rendered}");
        assert!(render_finding(&untied).starts_with("NOTE "), "{reason}");
        let mut config = RiprConfig::default();
        config.severity.findings.weakly_exposed = ConfigSeverity::Off;
        assert!(
            digest(&untied, &config).contains("severity: off,"),
            "{reason}"
        );
        // The marker only demotes a weak finding.
        let mut other = untied.clone();
        other.class = ExposureClass::ReachableUnrevealed;
        assert!(
            digest(&other, &default).contains("severity: warning,"),
            "{reason}"
        );
    }
}

/// #20570: when ripr could not follow the related test's own check, the digest
/// says it could not tell. It keeps "does not observe" for a check it did read,
/// and a finding whose reach is not established keeps that reason.
#[test]
fn weak_hint_says_could_not_tell_only_when_the_check_was_unread() {
    use crate::output::gap_vocabulary::{
        EXISTING_CHECK_UNREAD_SENTENCE, MISSING_DISCRIMINATOR_SENTENCE,
    };
    let digest = |finding: &Finding| {
        super::sections::render_finding_digest_with_config(
            finding,
            &RiprConfig::default(),
            Path::new("."),
            &[],
        )
    };
    let mut read = sample_finding();
    read.class = ExposureClass::WeaklyExposed;
    read.ripr.reveal.discriminate.state = StageState::Weak;
    let rendered = digest(&read);
    assert!(
        rendered.contains(MISSING_DISCRIMINATOR_SENTENCE),
        "{rendered}"
    );
    assert!(
        !rendered.contains(EXISTING_CHECK_UNREAD_SENTENCE),
        "{rendered}"
    );

    for line in [
        format!(
            "{}line_shape_unrecognised",
            crate::domain::UNTIED_STRONG_ORACLE_PREFIX
        ),
        "typescript_limitation_sample: typescript_dynamic_assertion_unresolved at test/a.test.ts:19"
            .to_string(),
        "typescript_limitation_sample: typescript_match_object_scalar_unresolved at test/a.test.ts:19"
            .to_string(),
    ] {
        let mut unread = read.clone();
        unread.evidence.push(line);
        let rendered = digest(&unread);
        assert!(rendered.contains(EXISTING_CHECK_UNREAD_SENTENCE), "{rendered}");
        assert!(!rendered.contains(MISSING_DISCRIMINATOR_SENTENCE), "{rendered}");

        unread.ripr.reach.state = StageState::Weak;
        let rendered = digest(&unread);
        assert!(!rendered.contains(EXISTING_CHECK_UNREAD_SENTENCE), "{rendered}");
    }
}

/// #15336: the `State:` words follow the selected finding's reach, and
/// the first-run legend (the same render `--legend` forces), the repeat
/// pointer and the `human-full` `Terms:` line never say these buckets
/// prove a reaching test. The rendered check JSON keeps the same summary,
/// class and severity for both cases.
#[test]
fn unconfirmed_reach_state_and_glossaries_do_not_claim_reach() -> Result<(), String> {
    let confirmed = sample_finding();
    let mut unconfirmed = confirmed.clone();
    unconfirmed.ripr.reach = stage(
        StageState::Weak,
        Confidence::Low,
        "No test is seen calling sample; tests share only a name token",
    );
    let possible = "State: a possible test gap (test reach not confirmed)";
    let mut pointer_config = RiprConfig::default();
    pointer_config.reports.human_legend = crate::config::HumanLegend::Pointer;
    let mut json = Vec::new();
    for (finding, unconfirmed_reach) in [(confirmed, false), (unconfirmed, true)] {
        let output = bounded_output_with_findings(vec![finding]);
        let rendered_json: serde_json::Value = serde_json::from_str(
            &crate::output::json::render_with_config(&output, &RiprConfig::default(), None),
        )
        .map_err(|err| err.to_string())?;
        let finding_json = &rendered_json["findings"][0];
        assert!(finding_json.is_object(), "{rendered_json}");
        json.push((
            rendered_json["summary"].clone(),
            finding_json["class"].clone(),
            finding_json["severity"].clone(),
        ));
        let first = super::render_bounded_with_config(&output, &RiprConfig::default());
        let repeat = super::render_bounded_with_config(&output, &pointer_config);
        let full = super::render_full_with_config(&output, &RiprConfig::default());
        for rendered in [&first, &repeat] {
            assert_eq!(rendered.contains(possible), unconfirmed_reach, "{rendered}");
            assert_eq!(
                rendered.contains("State: a test gap to inspect or repair"),
                !unconfirmed_reach,
                "{rendered}"
            );
        }
        for rendered in [&first, &full] {
            // `human-full` wraps its `Terms:` line; compare flowed text.
            let flowed = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(!flowed.contains("tests reach it but"), "{rendered}");
            assert!(
                flowed.contains(
                    "both can rest on a test link ripr could not confirm; the reach stage says which"
                ),
                "{rendered}"
            );
        }
        assert!(first.contains(super::HUMAN_EVIDENCE_LEGEND), "{first}");
        assert!(!first.contains("rerun with `--legend`"), "{first}");
        assert!(!repeat.contains("Summary terms:"), "{repeat}");
        assert_eq!(
            repeat.matches("    Terms: rerun with `--legend`").count(),
            1,
            "{repeat}"
        );
    }
    assert_eq!(json[0], json[1], "machine classes and counts must not move");
    Ok(())
}

/// rc rehearsal (py-pricing): Start here picked the card-less constant
/// finding at line 5 over the carded literal finding at line 11, so check
/// said "no ripr command routes this" while pilot had a card. A Python
/// finding with a repair card now outranks one without; classification
/// stays the same.
#[test]
fn start_here_prefers_a_python_finding_with_a_repair_card() {
    let uncarded = python_preview_finding(5, false);
    let carded = python_preview_finding(11, true);
    assert!(crate::output::python_repair_card::python_repair_card(&uncarded).is_none());
    assert!(crate::output::python_repair_card::python_repair_card(&carded).is_some());
    assert_eq!(
        crate::output::python_repair_card::python_repair_card(&carded)
            .map(|card| card.current_test_evidence),
        Some("tests/test_pricing.py:7 test_small_order_pays_shipping currently has oracle_strength=smoke, oracle_kind=smoke_only: assert shipping_fee(5)".to_string())
    );
    for findings in [
        vec![uncarded.clone(), carded.clone()],
        vec![carded.clone(), uncarded.clone()],
    ] {
        let output = CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.1".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("repo"),
            base: None,
            summary: Summary {
                probes: 2,
                findings: 2,
                weakly_exposed: 2,
                ..Summary::default()
            },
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
        };
        let rendered = render(&output);
        assert!(
            rendered.contains("State: preview language, advisory only"),
            "{rendered}"
        );
        assert!(
            rendered.contains("  File: pricing/__init__.py:11\n"),
            "{rendered}"
        );
        assert!(
            !rendered.contains("No repair is started for this finding"),
            "{rendered}"
        );
        assert!(
            rendered.contains("apply the next step below to the suggested test"),
            "{rendered}"
        );
    }
}

/// #2567: nothing was omitted, so the render must not advertise a hidden
/// remainder. The format pointers stay under `More:`.
#[test]
fn render_replaces_hidden_block_with_more_when_nothing_is_omitted() {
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
            findings: 1,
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

    let rendered = render(&output);

    assert!(rendered.contains(
        "\nMore: rerun with --format human-full (full evidence) or --format json (machine data)\n"
    ));
    assert!(!rendered.contains("Hidden:"));
    assert!(!rendered.contains("lower-priority finding(s) omitted"));
}

/// #2567: a real truncated remainder keeps the `Hidden:` heading and the
/// count line, because that is the section's entire purpose.
#[test]
fn render_keeps_hidden_block_when_findings_are_omitted() {
    let mut findings = Vec::new();
    for index in 0..3 {
        let mut finding = sample_finding();
        finding.id = format!("finding-{index}");
        finding.probe.location = SourceLocation::new(format!("src/f{index}.rs"), 1, 1);
        findings.push(finding);
    }
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 3,
            findings: 3,
            weakly_exposed: 3,
            ..Summary::default()
        },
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
    };

    let rendered = render(&output);

    assert!(rendered.contains("\nHidden:\n"));
    // #4395(b): unlabeled Rust-only remainder stays the count line with
    // no invented language or preview identity.
    assert!(
        rendered.contains("  2 lower-priority finding(s) omitted from default human output.\n")
    );
    assert!(!rendered.contains("preview"));
    // #20589: the two other views are one line, inside the Hidden block.
    assert!(rendered.contains("\n  More: rerun with --format human-full"));
    assert!(!rendered.contains("\nMore:"));
}

/// #4320: the `Hidden:` block must name what it hides by
/// `file:line (class)` so a reader can confirm a file they care about was
/// covered without a rerun.
#[test]
fn hidden_block_lists_omitted_findings_by_file_line_and_class() {
    let findings = (0..3)
        .map(|index| {
            let mut finding = sample_finding();
            finding.id = format!("finding-{index}");
            finding.probe.location = SourceLocation::new(format!("src/f{index}.rs"), 1, 1);
            finding
        })
        .collect::<Vec<_>>();

    let rendered = render(&bounded_output_with_findings(findings));

    assert!(
        rendered.contains("    - src/f1.rs:1 (weak)\n"),
        "{rendered}"
    );
    assert!(
        rendered.contains("    - src/f2.rs:1 (weak)\n"),
        "{rendered}"
    );
}

/// #4320: when the #3281 candidate filter hides every finding, the run is
/// all base-side evidence — the honest framing names that (with the
/// human-full rerun pointer), not a lower-priority framing, and the
/// suppressed-by-policy claim must not fire when nothing was suppressed.
#[test]
fn hidden_block_all_base_side_run_names_base_side_evidence() {
    let findings = (0..2)
        .map(|index| {
            let mut finding = sample_finding();
            finding.id = format!("base-finding-{index}");
            finding.probe.location = SourceLocation::new(format!("src/base_{index}.rs"), 1, 1);
            finding.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
            finding
        })
        .collect::<Vec<_>>();

    let rendered = render(&bounded_output_with_findings(findings));

    // #15335: a removal-only run names why nothing is selected.
    assert!(
        rendered.contains(
            "  State: every finding left is on removed code, so ripr suggests no new test\n"
        ),
        "{rendered}"
    );
    assert!(
        !rendered.contains("no gap selected for repair"),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "  Safe next action: the diff removes code, so ripr suggests no new test; still check the removal: a test that appears to check removed behavior may need updating, and removed behavior no test checks deserves a manual look. Static evidence on the removed code: 2 partly noticed. Rerun with --format human-full for the evidence on each removed line\n"
        ),
        "{rendered}"
    );
    assert!(!rendered.contains("suppressed by policy"), "{rendered}");
    // #20589: the `Removed code` block lists both lines, so Hidden states the
    // count and does not list them again.
    let (above, hidden) = rendered
        .split_once("\nHidden:\n")
        .unwrap_or((rendered.as_str(), ""));
    assert!(above.contains("    - src/base_0.rs "), "{rendered}");
    assert!(above.contains("    - src/base_1.rs "), "{rendered}");
    assert!(!hidden.contains("    - src/"), "{rendered}");
    assert!(!hidden.contains("Hidden classes:"), "{rendered}");
    assert!(
        rendered.contains(
            "  All 2 finding(s) are base-side evidence, not candidate edit targets — rerun with --format human-full for the full evidence.\n"
        ),
        "{rendered}"
    );
    assert!(
        !rendered.contains("lower-priority finding(s) omitted"),
        "the all-base-side case must not use the lower-priority framing:\n{rendered}"
    );
}

/// #4320 review: `unresolved_subject` is the explicit unknown (#3281), not
/// base-side evidence. A run where nothing is resolved must not call the
/// findings base-side — the wording preserves the unknown-currentness
/// distinction on both the Hidden line and the safe action.
#[test]
fn hidden_block_unresolved_subject_run_names_the_unknown_not_base_side() {
    let findings = (0..2)
        .map(|index| {
            let mut finding = sample_finding();
            finding.id = format!("unresolved-finding-{index}");
            finding.probe.location =
                SourceLocation::new(format!("src/unresolved_{index}.rs"), 1, 1);
            finding.source_currentness = crate::domain::SourceCurrentness::UnresolvedSubject;
            finding
        })
        .collect::<Vec<_>>();

    let rendered = render(&bounded_output_with_findings(findings));

    assert!(
        rendered.contains("State: no gap selected for repair"),
        "{rendered}"
    );
    assert!(
        !rendered.contains("base-side evidence"),
        "unknown currentness must not read as base-side:\n{rendered}"
    );
    assert!(
        rendered.contains(
            "  All 2 finding(s) have unresolved subject currentness — not established base-side or candidate edit targets; rerun with --format human-full for the full evidence.\n"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "  Safe next action: no finding is resolved to the candidate (subject currentness unresolved); rerun with --format human-full to inspect the full evidence before treating this run as actionable\n"
        ),
        "{rendered}"
    );
}

/// #4320 review: a mixed no-selection run names both dispositions with
/// their counts instead of collapsing them into one claim.
#[test]
fn hidden_block_mixed_currentness_run_names_base_side_and_unresolved_counts() {
    let mut base = sample_finding();
    base.id = "mixed-base".to_string();
    base.probe.location = SourceLocation::new("src/mixed_base.rs".to_string(), 1, 1);
    base.source_currentness = crate::domain::SourceCurrentness::MovedOrRenamed;
    let mut unresolved = sample_finding();
    unresolved.id = "mixed-unresolved".to_string();
    unresolved.probe.location = SourceLocation::new("src/mixed_unresolved.rs".to_string(), 1, 1);
    unresolved.source_currentness = crate::domain::SourceCurrentness::UnresolvedSubject;

    let rendered = render(&bounded_output_with_findings(vec![base, unresolved]));

    assert!(
        rendered.contains(
            "  None of the 2 finding(s) is a candidate edit target (1 base-side, 1 unresolved currentness) — rerun with --format human-full for the full evidence.\n"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "  Safe next action: no finding is a candidate edit target (1 base-side, 1 unresolved currentness); rerun with --format human-full to inspect the full evidence before treating this run as actionable\n"
        ),
        "{rendered}"
    );
}

/// #5017: on a multi-finding, unsuppressed run the header denominator
/// and the `Hidden:` omitted count must reconcile at a glance: M
/// unsuppressed = 1 rendered finding + (M - 1) omitted below. The header
/// word is `unsuppressed`, never `shown`, so it cannot be read as
/// "rendered" while the Hidden block names the remainder.
#[test]
fn header_and_hidden_denominators_reconcile_on_multi_finding_run() {
    let findings = (0..3)
        .map(|index| {
            let mut finding = sample_finding();
            finding.id = format!("finding-{index}");
            finding.probe.location = SourceLocation::new(format!("src/f{index}.rs"), 1, 1);
            finding
        })
        .collect::<Vec<_>>();

    let rendered = render(&bounded_output_with_findings(findings));

    assert!(
        rendered.contains("Summary: 3 changed behaviors checked"),
        "header denominator must count every behavior; got:\n{rendered}"
    );
    // #20589: nothing is suppressed, so the header adds no second count.
    assert!(
        !rendered.contains("found, 0 suppressed"),
        "a count equal to the behaviors must not repeat; got:\n{rendered}"
    );
    assert!(
        rendered.contains("  2 lower-priority finding(s) omitted from default human output.\n"),
        "Hidden count must name the rendered/omitted remainder; got:\n{rendered}"
    );
    assert!(
        !rendered.contains("finding(s) shown"),
        "the word 'shown' must not survive the #5017 rename; got:\n{rendered}"
    );
}

/// #5021: when a top gap is selected, an all-base-side omitted set is
/// still base-side evidence — never a lower-priority candidate — so the
/// count line names the disposition instead of labeling it
/// lower-priority.
#[test]
fn hidden_block_selected_all_base_side_omitted_names_base_side_evidence() {
    let mut selected = sample_finding();
    selected.id = "selected-gap".to_string();
    selected.probe.location = SourceLocation::new("src/selected.rs", 1, 1);
    let mut base = sample_finding();
    base.id = "omitted-base".to_string();
    base.probe.location = SourceLocation::new("src/base.rs", 1, 1);
    base.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;

    let rendered = render(&bounded_output_with_findings(vec![selected, base]));

    assert!(
        rendered.contains("State: a test gap to inspect or repair"),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "  All 1 omitted finding(s) are base-side evidence, not candidate edit targets.\n"
        ),
        "{rendered}"
    );
    assert!(
        !rendered.contains("lower-priority finding(s) omitted"),
        "base-side evidence must not read as lower-priority:\n{rendered}"
    );
    assert!(
        rendered.contains(
            "    - src/base.rs:1 (weak); kind: predicate; reason: missing strong oracle\n"
        ),
        "{rendered}"
    );
}

/// #5021: when a top gap is selected and the omitted set mixes
/// lower-ranked candidates with base-side evidence, the count line names
/// the mix with its own counts instead of promoting the base-side
/// findings to lower-priority candidates. #7643: the bullets append each
/// finding's currentness category so the two clauses connect to rows.
#[test]
fn hidden_block_selected_mixed_omitted_names_base_side_count() {
    // Ranking ties break on file path (see `triage_rank`), so the
    // intended top gap must sort before the omitted candidates.
    let mut selected = sample_finding();
    selected.id = "selected-gap".to_string();
    selected.probe.location = SourceLocation::new("src/a_selected.rs", 1, 1);
    let mut base = sample_finding();
    base.id = "omitted-base".to_string();
    base.probe.location = SourceLocation::new("src/base.rs", 1, 1);
    base.source_currentness = crate::domain::SourceCurrentness::MovedOrRenamed;
    let mut lower = sample_finding();
    lower.id = "omitted-lower".to_string();
    lower.probe.location = SourceLocation::new("src/lower.rs", 1, 1);

    let rendered = render(&bounded_output_with_findings(vec![selected, base, lower]));

    assert!(
        rendered.contains(
            "  2 finding(s) omitted: 1 lower-priority, 1 base-side evidence (not candidate edit targets).\n"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains("  Not listed: 1 in old code (not an edit target)\n"),
        "{rendered}"
    );
    assert!(
        rendered.contains("    - src/lower.rs:1 (weak)\n"),
        "{rendered}"
    );
}

/// #8389: the Summary names how many counted findings are base-side
/// evidence, and the Hidden count equals the listed bullets; an output
/// with no base-side finding keeps the Summary line unchanged.
#[test]
fn summary_names_base_side_findings_and_hidden_total_matches_bullets() {
    let mut selected = sample_finding();
    selected.id = "selected-gap".to_string();
    selected.probe.location = SourceLocation::new("src/selected.rs", 1, 1);
    let mut base_a = sample_finding();
    base_a.id = "omitted-base-a".to_string();
    base_a.probe.location = SourceLocation::new("src/a.rs", 1, 1);
    base_a.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    let mut base_b = sample_finding();
    base_b.id = "omitted-base-b".to_string();
    base_b.probe.location = SourceLocation::new("src/b.rs", 1, 1);
    base_b.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    let mut lower = sample_finding();
    lower.id = "omitted-lower".to_string();
    lower.probe.location = SourceLocation::new("src/lower.rs", 1, 1);

    let with_base = render(&bounded_output_with_findings(vec![
        selected.clone(),
        base_a,
        base_b,
        lower.clone(),
    ]));
    assert!(
        with_base.contains("(2 base-side evidence, not candidate edit targets)\n"),
        "{with_base}"
    );
    assert!(
        with_base.contains(
            "  3 finding(s) omitted: 1 lower-priority, 2 base-side evidence (not candidate edit targets).\n"
        ),
        "{with_base}"
    );
    assert!(
        with_base.contains("  Not listed: 2 in old code (not an edit target)\n"),
        "{with_base}"
    );
    assert!(
        with_base.contains("src/selected.rs:1 (weak)\n"),
        "{with_base}"
    );

    let without_base = render(&bounded_output_with_findings(vec![selected, lower]));
    assert!(
        !without_base.contains("base-side evidence"),
        "{without_base}"
    );
}

/// #5021: `unresolved_subject` is the explicit unknown, not base-side
/// evidence; when it shares the omitted set with a selected top gap and
/// a lower-ranked candidate, the count line names it as unresolved
/// currentness, with its own clause.
#[test]
fn hidden_block_selected_unresolved_omitted_names_the_unknown_not_base_side() {
    let mut selected = sample_finding();
    selected.id = "selected-gap".to_string();
    selected.probe.location = SourceLocation::new("src/selected.rs", 1, 1);
    let mut unresolved = sample_finding();
    unresolved.id = "omitted-unresolved".to_string();
    unresolved.probe.location = SourceLocation::new("src/unresolved.rs", 1, 1);
    unresolved.source_currentness = crate::domain::SourceCurrentness::UnresolvedSubject;
    let mut lower = sample_finding();
    lower.id = "omitted-lower".to_string();
    lower.probe.location = SourceLocation::new("src/lower.rs", 1, 1);

    let rendered = render(&bounded_output_with_findings(vec![
        selected, unresolved, lower,
    ]));

    assert!(
        rendered.contains(
            "  2 finding(s) omitted: 1 lower-priority, 1 unresolved currentness (not candidate edit targets).\n"
        ),
        "{rendered}"
    );
    assert!(
        !rendered.contains("base-side evidence"),
        "unresolved currentness must not read as base-side:\n{rendered}"
    );
}

/// #5021 renderer-pin companion: a selected run whose omitted set is all
/// lower-priority candidates keeps the legacy single clause byte-for-byte
/// (also pinned by `render_keeps_hidden_block_when_findings_are_omitted`).
#[test]
fn hidden_block_selected_all_lower_priority_omitted_keeps_legacy_line() {
    let mut selected = sample_finding();
    selected.id = "selected-gap".to_string();
    selected.probe.location = SourceLocation::new("src/selected.rs", 1, 1);
    let mut lower = sample_finding();
    lower.id = "omitted-lower".to_string();
    lower.probe.location = SourceLocation::new("src/lower.rs", 1, 1);

    let rendered = render(&bounded_output_with_findings(vec![selected, lower]));

    assert!(
        rendered.contains("  1 lower-priority finding(s) omitted from default human output.\n"),
        "{rendered}"
    );
}

/// #4320: the `Hidden:` list is itself a bounded window — beyond the
/// `HIDDEN_FINDINGS_LISTED` row cap it discloses the remainder instead of
/// printing every identity, keeping the default surface bounded.
#[test]
fn hidden_block_list_discloses_remainder_beyond_its_window() -> Result<(), &'static str> {
    let mut findings = (0..26)
        .map(|index| {
            let mut finding = sample_finding();
            finding.id = format!("finding-{index}");
            finding.probe.location = SourceLocation::new("src/f.rs", index + 1, 1);
            finding
        })
        .collect::<Vec<_>>();

    // Rows with a kind and reason are kept when nothing omitted is on current
    // code (#21212).
    for finding in findings.iter_mut().skip(1) {
        finding.source_currentness = crate::domain::SourceCurrentness::UnresolvedSubject;
    }

    let rendered = render(&bounded_output_with_findings(findings));

    assert!(
        rendered.contains("All 25 omitted finding(s) have unresolved subject currentness"),
        "{rendered}"
    );
    assert_eq!(
        rendered
            .lines()
            .filter(|line| line.starts_with("    - src/f.rs:"))
            .count(),
        20,
        "the list window stays bounded:\n{rendered}"
    );
    assert!(
        rendered.contains(
            "    - … and 5 more omitted finding(s): 5 weak. For all JSON IDs, set RIPR_CHECK_FINDINGS_BYTES=0.\n"
        ),
        "{rendered}"
    );
    let start = rendered
        .find("    - … and ")
        .ok_or("missing hidden remainder")?;
    let footer = &rendered[start..];
    assert_eq!(footer.matches("--format json").count(), 1, "{footer}");
    let remainder = footer.lines().next().unwrap_or_default();
    assert!(
        remainder.len() <= 125,
        "hidden remainder line grew: {remainder}"
    );
    assert!(
        rendered.lines().count() < 150,
        "the default surface stays bounded with many findings"
    );
    Ok(())
}

/// On a diff with more omitted findings than the `Hidden:` window, the
/// window names the gap-class findings rather than the first files in
/// path order, keeps file and line order among the rows it names, and the
/// remainder line says which classes fell outside it.
#[test]
fn hidden_block_window_names_gap_findings_before_already_noticed_ones() {
    let mut findings = Vec::new();
    let mut selected = sample_finding();
    selected.id = "selected-gap".to_string();
    selected.probe.location = SourceLocation::new("src/a_selected.rs", 1, 1);
    findings.push(selected);
    // 24 already-noticed findings in the alphabetically first files.
    for index in 0..24 {
        let mut finding = sample_finding();
        finding.id = format!("exposed-{index}");
        finding.class = ExposureClass::Exposed;
        finding.probe.location = SourceLocation::new(format!("src/b{index:02}.rs"), 1, 1);
        findings.push(finding);
    }
    // Three gaps in files that sort after every one of them.
    for index in 0..3 {
        let mut finding = sample_finding();
        finding.id = format!("late-gap-{index}");
        finding.probe.location = SourceLocation::new(format!("src/z{index}.rs"), 7, 1);
        findings.push(finding);
    }

    // Rows with a kind and reason are kept when nothing omitted is on current
    // code (#21212).
    for finding in findings.iter_mut().skip(1) {
        finding.source_currentness = crate::domain::SourceCurrentness::UnresolvedSubject;
    }

    let rendered = render(&bounded_output_with_findings(findings));

    let rows: Vec<&str> = rendered
        .lines()
        .filter(|line| line.starts_with("    - src/"))
        .collect();
    assert_eq!(rows.len(), 20, "the window stays bounded:\n{rendered}");
    for index in 0..3 {
        assert!(
            rows.iter()
                .any(|row| row.starts_with(&format!("    - src/z{index}.rs:7 (weak)"))),
            "gap in src/z{index}.rs is named:\n{rendered}"
        );
    }
    // The first 17 already-noticed rows fill the rest of the window, and
    // the named rows keep the report's file order (gaps last here).
    assert!(rows[0].starts_with("    - src/b00.rs:1 "), "{rendered}");
    assert!(rows[16].starts_with("    - src/b16.rs:1 "), "{rendered}");
    assert!(rows[17].starts_with("    - src/z0.rs:7 "), "{rendered}");
    assert!(!rendered.contains("    - src/b17.rs:"), "{rendered}");
    let exposed_label = ExposureClass::Exposed.plain_label_with_stage();
    assert!(
        rendered.contains(&format!(
            "    - … and 7 more omitted finding(s): 7 {exposed_label}. For all JSON IDs, set RIPR_CHECK_FINDINGS_BYTES=0.\n"
        )),
        "{rendered}"
    );
}

/// #14299: omitted findings that share file, owner, class, currentness and
/// reason print as one row naming the line span, count and kinds. A
/// different owner or class keeps its own row.
#[test]
fn hidden_block_groups_same_owner_class_and_reason_into_one_row() {
    let mut findings = Vec::new();
    let mut selected = sample_finding();
    selected.id = "selected-gap".to_string();
    selected.probe.location = SourceLocation::new("src/a_selected.rs", 1, 1);
    findings.push(selected);
    for line in 10..16 {
        let mut finding = sample_finding();
        finding.id = format!("parse-{line}");
        finding.class = ExposureClass::Exposed;
        finding.probe.owner = Some(SymbolId("src/lib.rs::parse".to_string()));
        finding.probe.family = if line % 2 == 0 {
            ProbeFamily::Predicate
        } else {
            ProbeFamily::ReturnValue
        };
        finding.probe.location = SourceLocation::new("src/lib.rs", line, 1);
        findings.push(finding);
    }
    let mut other_owner = sample_finding();
    other_owner.id = "other".to_string();
    other_owner.class = ExposureClass::Exposed;
    other_owner.probe.owner = Some(SymbolId("src/lib.rs::other".to_string()));
    other_owner.probe.location = SourceLocation::new("src/lib.rs", 12, 1);
    findings.push(other_owner);
    let mut other_class = sample_finding();
    other_class.id = "unknown".to_string();
    other_class.class = ExposureClass::StaticUnknown;
    other_class.probe.owner = Some(SymbolId("src/lib.rs::parse".to_string()));
    other_class.probe.location = SourceLocation::new("src/lib.rs", 13, 1);
    findings.push(other_class);

    // Rows with a kind and reason are kept when nothing omitted is on current
    // code (#21212).
    for finding in findings.iter_mut().skip(1) {
        finding.source_currentness = crate::domain::SourceCurrentness::UnresolvedSubject;
    }

    let rendered = render(&bounded_output_with_findings(findings));

    let rows: Vec<&str> = rendered
        .lines()
        .filter(|line| line.starts_with("    - src/"))
        .collect();
    assert_eq!(rows.len(), 3, "{rendered}");
    let exposed = ExposureClass::Exposed.plain_label_with_stage();
    assert!(
        rows[0].starts_with(&format!(
            "    - src/lib.rs:10-15 ({exposed}); 6 changed behaviors in `parse`; kinds: predicate, return_value; reason: "
        )),
        "{rendered}"
    );
    assert!(
        rows[1].starts_with(&format!("    - src/lib.rs:12 ({exposed}); kind: ")),
        "{rendered}"
    );
    assert!(rows[2].starts_with("    - src/lib.rs:13 ("), "{rendered}");
    assert!(
        rendered.contains("  All 8 omitted finding(s) have unresolved subject currentness"),
        "{rendered}"
    );
    assert!(!rendered.contains("more omitted finding(s)"), "{rendered}");
}

/// #14299: findings with no resolved owner never group, and a legacy
/// repeat row before a grouped row keeps its count and position.
#[test]
fn hidden_block_keeps_owner_less_rows_apart_and_orders_mixed_rows() {
    let mut findings = Vec::new();
    let mut selected = sample_finding();
    selected.id = "selected-gap".to_string();
    selected.probe.location = SourceLocation::new("src/a_selected.rs", 1, 1);
    findings.push(selected);
    // Report (file, line) order: two owner-less at 3, owned 5 and 6,
    // owner-less 8.
    for (line, owned) in [(3, false), (3, false), (5, true), (6, true), (8, false)] {
        let mut finding = sample_finding();
        finding.id = format!("finding-{line}-{owned}");
        finding.class = ExposureClass::Exposed;
        if owned {
            finding.probe.owner = Some(SymbolId("src/lib.rs::parse".to_string()));
        }
        finding.probe.location = SourceLocation::new("src/lib.rs", line, 1);
        findings.push(finding);
    }

    // Rows with a kind and reason are kept when nothing omitted is on current
    // code (#21212).
    for finding in findings.iter_mut().skip(1) {
        finding.source_currentness = crate::domain::SourceCurrentness::UnresolvedSubject;
    }

    let rendered = render(&bounded_output_with_findings(findings));

    let rows: Vec<&str> = rendered
        .lines()
        .filter(|line| line.starts_with("    - src/"))
        .collect();
    assert_eq!(rows.len(), 3, "{rendered}");
    assert!(rows[0].starts_with("    - src/lib.rs:3 ("), "{rendered}");
    assert!(rows[0].ends_with(" (x2)"), "{rendered}");
    assert!(
        rows[1].starts_with("    - src/lib.rs:5-6 (")
            && rows[1].contains("; 2 changed behaviors in `parse`; kind: predicate; "),
        "{rendered}"
    );
    assert!(rows[2].starts_with("    - src/lib.rs:8 ("), "{rendered}");
    assert!(!rows[2].contains(" (x"), "{rendered}");
}

/// #14299: the window bounds rows, and a grouped row is chosen by its best
/// member's priority; the remainder counts the findings in unlisted rows.
#[test]
fn hidden_block_window_counts_grouped_rows_and_remainder_findings() {
    let mut findings = Vec::new();
    let mut selected = sample_finding();
    selected.id = "selected-gap".to_string();
    selected.probe.location = SourceLocation::new("src/a_selected.rs", 1, 1);
    findings.push(selected);
    for index in 0..25 {
        let mut finding = sample_finding();
        finding.id = format!("exposed-{index}");
        finding.class = ExposureClass::Exposed;
        finding.probe.location = SourceLocation::new(format!("src/b{index:02}.rs"), 1, 1);
        findings.push(finding);
    }
    // 30 gaps in one late Python owner: no stub route, so they group.
    for line in 1..31 {
        let mut finding = sample_finding();
        finding.id = format!("py-gap-{line}");
        finding.probe.owner = Some(SymbolId("python:src/z.py::shorten".to_string()));
        finding.probe.location = SourceLocation::new("src/z.py", line, 1);
        findings.push(finding);
    }

    // Rows with a kind and reason are kept when nothing omitted is on current
    // code (#21212).
    for finding in findings.iter_mut().skip(1) {
        finding.source_currentness = crate::domain::SourceCurrentness::UnresolvedSubject;
    }

    let rendered = render(&bounded_output_with_findings(findings));

    let rows: Vec<&str> = rendered
        .lines()
        .filter(|line| line.starts_with("    - src/"))
        .collect();
    assert_eq!(rows.len(), 20, "{rendered}");
    assert!(
        rows[19].starts_with(
            "    - src/z.py:1-30 (weak); 30 changed behaviors in `shorten`; kind: predicate; reason: "
        ),
        "{rendered}"
    );
    assert!(rows[18].starts_with("    - src/b18.rs:1 "), "{rendered}");
    let exposed = ExposureClass::Exposed.plain_label_with_stage();
    assert!(
        rendered.contains(&format!(
            "    - … and 6 more omitted finding(s): 6 {exposed}. "
        )),
        "{rendered}"
    );
}

/// #14299: at the window boundary a grouped row competes with its best
/// member, not its first. Within one group only the repair-route tie break
/// differs, so the group's first member (no next step) ranks below a
/// rival singleton while its later member (with one) ranks above it.
#[test]
fn hidden_block_window_ranks_a_group_by_its_best_member() {
    let mut findings = Vec::new();
    let mut selected = sample_finding();
    selected.id = "selected-gap".to_string();
    selected.probe.location = SourceLocation::new("src/a_selected.py", 1, 1);
    findings.push(selected);
    let routed = Some("Add a discriminating assertion.".to_string());
    for index in 0..19 {
        let mut finding = sample_finding();
        finding.id = format!("routed-{index}");
        finding.probe.owner = Some(SymbolId(format!("python:src/b{index:02}.py::f")));
        finding.probe.location = SourceLocation::new(format!("src/b{index:02}.py"), 1, 1);
        finding.recommended_next_step = routed.clone();
        findings.push(finding);
    }
    // The rival: one unrouted singleton that sorts before the group.
    let mut rival = sample_finding();
    rival.id = "rival".to_string();
    rival.probe.owner = Some(SymbolId("python:src/c_rival.py::g".to_string()));
    rival.probe.location = SourceLocation::new("src/c_rival.py", 1, 1);
    rival.recommended_next_step = None;
    findings.push(rival);
    for (line, step) in [(1, None), (2, routed.clone())] {
        let mut finding = sample_finding();
        finding.id = format!("group-{line}");
        finding.probe.owner = Some(SymbolId("python:src/z.py::shorten".to_string()));
        finding.probe.location = SourceLocation::new("src/z.py", line, 1);
        finding.recommended_next_step = step;
        findings.push(finding);
    }

    // Rows with a kind and reason are kept when nothing omitted is on current
    // code (#21212).
    for finding in findings.iter_mut().skip(1) {
        finding.source_currentness = crate::domain::SourceCurrentness::UnresolvedSubject;
    }

    let rendered = render(&bounded_output_with_findings(findings));

    let rows: Vec<&str> = rendered
        .lines()
        .filter(|line| line.starts_with("    - src/"))
        .collect();
    assert_eq!(rows.len(), 20, "{rendered}");
    assert!(
        rows[19].starts_with("    - src/z.py:1-2 (weak); 2 changed behaviors in `shorten`; "),
        "the group's routed later member must win it the last row: {rendered}"
    );
    assert!(
        !rendered.contains("src/c_rival.py"),
        "the unrouted rival must fall to the remainder: {rendered}"
    );
    assert!(
        rendered.contains("    - … and 1 more omitted finding(s): 1 "),
        "{rendered}"
    );
}

/// #21212: gaps in one file share a row that names every line. A finding whose
/// row carries a command keeps its own row (see `possible_gaps::split`).
#[test]
fn hidden_block_names_gaps_in_one_file_on_one_row() {
    let mut findings = Vec::new();
    let mut selected = sample_finding();
    selected.id = "selected-gap".to_string();
    selected.probe.location = SourceLocation::new("src/a_selected.rs", 1, 1);
    findings.push(selected);
    for line in [7, 9] {
        let mut finding = sample_finding();
        finding.id = format!("gap-{line}");
        finding.probe.owner = Some(SymbolId(format!("src/sample.rs::owner_{line}")));
        finding.probe.location = SourceLocation::new("src/sample.rs", line, 1);
        findings.push(finding);
    }

    let rendered = render(&bounded_output_with_findings(findings));

    assert!(
        rendered.contains("    - src/sample.rs:7, 9 (weak)\n"),
        "{rendered}"
    );
    assert_eq!(rendered.matches("\n    - src/").count(), 1, "{rendered}");
}

/// The remainder line counts every finding outside the window by class,
/// including findings that share an id with a listed row.
#[test]
fn hidden_block_remainder_names_each_unlisted_class_by_position() {
    let mut findings = Vec::new();
    let mut selected = sample_finding();
    selected.id = "selected-gap".to_string();
    selected.probe.location = SourceLocation::new("src/a_selected.rs", 1, 1);
    findings.push(selected);
    // 20 gaps fill the window; every other finding reuses one of their ids.
    for index in 0..20 {
        let mut finding = sample_finding();
        finding.id = "shared-id".to_string();
        finding.probe.location = SourceLocation::new(format!("src/g{index:02}.rs"), 1, 1);
        findings.push(finding);
    }
    for index in 0..2 {
        let mut finding = sample_finding();
        finding.id = "shared-id".to_string();
        finding.class = ExposureClass::StaticUnknown;
        finding.probe.location = SourceLocation::new(format!("src/u{index}.rs"), 1, 1);
        findings.push(finding);
    }
    for index in 0..4 {
        let mut finding = sample_finding();
        finding.id = "shared-id".to_string();
        finding.class = ExposureClass::Exposed;
        finding.probe.location = SourceLocation::new(format!("src/x{index}.rs"), 1, 1);
        findings.push(finding);
    }

    // Rows with a kind and reason are kept when nothing omitted is on current
    // code (#21212).
    for finding in findings.iter_mut().skip(1) {
        finding.source_currentness = crate::domain::SourceCurrentness::UnresolvedSubject;
    }

    let rendered = render(&bounded_output_with_findings(findings));

    let remainder = rendered
        .lines()
        .find(|line| line.contains("more omitted finding(s)"))
        .unwrap_or_default();
    let exposed = format!("4 {}", ExposureClass::Exposed.plain_label_with_stage());
    let unknown = format!(
        "2 {}",
        ExposureClass::StaticUnknown.plain_label_with_stage()
    );
    assert!(
        remainder.contains("… and 6 more omitted finding(s): "),
        "{rendered}"
    );
    assert!(remainder.contains(&exposed), "{rendered}");
    assert!(remainder.contains(&unknown), "{rendered}");
    assert!(!rendered.contains("    - src/u0.rs:"), "{rendered}");
    assert!(!rendered.contains("    - src/x0.rs:"), "{rendered}");
}

#[test]
fn hidden_identity_completeness_requires_unbounded_json() -> Result<(), String> {
    let findings = (0..26)
        .map(|index| {
            let mut finding = sample_finding();
            finding.id = format!("finding-{index}");
            finding.probe.location = SourceLocation::new("src/f.rs", index + 1, 1);
            finding.probe.id = ProbeId(format!("probe-{index}"));
            if index == 0 {
                finding.probe.expression = "x".repeat(1_000_001);
            } else {
                finding.source_currentness = crate::domain::SourceCurrentness::UnresolvedSubject;
            }
            finding
        })
        .collect::<Vec<_>>();
    let output = bounded_output_with_findings(findings);
    let bounded: serde_json::Value = serde_json::from_str(&crate::output::json::render(&output))
        .map_err(|error| error.to_string())?;
    assert_eq!(bounded["findings"].as_array().map(Vec::len), Some(1));
    assert_eq!(bounded["summary"]["findings"], 26);
    assert_eq!(
        bounded["run_limitations"][0]["downstream_consumable"],
        false
    );
    let full = crate::output::json::render_with_config(
        &output,
        &crate::config::RiprConfig::default(),
        None,
    );
    let full: serde_json::Value = serde_json::from_str(&full).map_err(|error| error.to_string())?;
    assert_eq!(full["findings"].as_array().map(Vec::len), Some(26));
    assert_eq!(full["findings"][25]["id"], "finding-25");
    let human = render(&output);
    assert!(
        human.contains("All 25 omitted finding(s) have unresolved subject currentness"),
        "{human}"
    );
    assert!(human.contains("5 more omitted finding(s)"), "{human}");
    assert!(
        human.contains("RIPR_CHECK_FINDINGS_BYTES=0"),
        "full identity recovery must remove the JSON budget: {human}"
    );
    Ok(())
}

#[test]
fn hidden_identity_window_discloses_only_a_real_tail() {
    for (total, remainder) in [(0, 0), (1, 0), (21, 0), (22, 1)] {
        let findings = (0..total)
            .map(|index| {
                let mut finding = sample_finding();
                finding.id = format!("finding-{index}");
                finding.probe.id = ProbeId(format!("probe-{index}"));
                finding.probe.location = SourceLocation::new("src/f.rs", index + 1, 1);
                if index > 0 {
                    finding.source_currentness =
                        crate::domain::SourceCurrentness::UnresolvedSubject;
                }
                finding
            })
            .collect::<Vec<_>>();
        let human = render(&bounded_output_with_findings(findings));
        assert_eq!(
            human.contains("RIPR_CHECK_FINDINGS_BYTES=0"),
            remainder > 0,
            "total {total}: {human}"
        );
        assert_eq!(
            human.contains("more omitted finding(s)"),
            remainder > 0,
            "total {total}: {human}"
        );
        if remainder > 0 {
            assert!(human.contains("1 more omitted finding(s)"), "{human}");
        }
    }
}

/// #4395(b): mixed-repo remainder must name the omitted preview-language
/// identity. Ranking still selects the Rust gap; the Hidden line is how
/// a reader learns the omitted finding was Python preview.
#[test]
fn hidden_line_names_omitted_preview_language_identity() {
    let mut rust = sample_finding();
    rust.id = "rust-gap".to_string();
    rust.language = Some(LanguageId::Rust);
    rust.language_status = Some(LanguageStatus::Stable);
    rust.probe.location = SourceLocation::new("src/lib.rs", 4, 1);

    let mut python = sample_finding();
    python.id = "python-preview-gap".to_string();
    python.language = Some(LanguageId::Python);
    python.language_status = Some(LanguageStatus::Preview);
    python.probe.location = SourceLocation::new("src/margin.py", 2, 1);
    python.recommended_next_step = Some("Add a Python preview assertion.".to_string());

    let rendered = render(&bounded_output_with_findings(vec![rust, python]));

    assert!(rendered.contains("State: a test gap to inspect or repair"));
    assert!(rendered.contains("File: src/lib.rs:4"));
    assert!(!rendered.contains("File: src/margin.py:2"));
    assert!(
        rendered.contains(
            "  1 lower-priority finding(s) omitted from default human output (Python preview: 1).\n"
        ),
        "Hidden line must name omitted Python preview identity; got:\n{rendered}"
    );
}

/// #4395(b): labeled Rust-only remainder must stay byte-identical to the
/// count line. Adding identity for every omitted Rust finding would churn
/// the default human surface without answering the mixed-repo question.
#[test]
fn hidden_line_stays_count_only_when_omitted_findings_are_labeled_rust() {
    let mut findings = Vec::new();
    for index in 0..3 {
        let mut finding = sample_finding();
        finding.id = format!("rust-{index}");
        finding.language = Some(LanguageId::Rust);
        finding.language_status = Some(LanguageStatus::Stable);
        finding.probe.location = SourceLocation::new(format!("src/f{index}.rs"), 1, 1);
        findings.push(finding);
    }

    let rendered = render(&bounded_output_with_findings(findings));

    assert!(
        rendered.contains("  2 lower-priority finding(s) omitted from default human output.\n")
    );
    assert!(
        !rendered.contains("Rust:"),
        "Rust-only Hidden line must not grow a language breakdown; got:\n{rendered}"
    );
    assert!(!rendered.contains("preview"));
}

/// #4395(b): when every omitted finding is preview, name that language
/// even if Start here is already `preview_limited`.
#[test]
fn hidden_line_names_preview_identity_when_all_omitted_findings_are_preview() {
    let mut findings = Vec::new();
    for index in 0..3 {
        let mut finding = sample_finding();
        finding.id = format!("python-{index}");
        finding.language = Some(LanguageId::Python);
        finding.language_status = Some(LanguageStatus::Preview);
        finding.probe.location = SourceLocation::new(format!("src/f{index}.py"), 1, 1);
        findings.push(finding);
    }

    let rendered = render(&bounded_output_with_findings(findings));

    assert!(rendered.contains("State: preview language, advisory only"));
    assert!(
        rendered.contains(
            "  2 lower-priority finding(s) omitted from default human output (Python preview: 2).\n"
        ),
        "preview-only remainder must still name Python preview identity; got:\n{rendered}"
    );
}

/// #4395(b): preview status without a language id must not invent a
/// language name. The count line still warns that omitted findings may
/// include preview-language evidence.
#[test]
fn hidden_line_hedges_unlabeled_preview_omitted_findings() {
    let mut selected = sample_finding();
    selected.id = "rust-selected".to_string();
    selected.language = Some(LanguageId::Rust);
    selected.probe.location = SourceLocation::new("src/lib.rs", 1, 1);

    let mut omitted = sample_finding();
    omitted.id = "unlabeled-preview".to_string();
    omitted.language = None;
    omitted.language_status = Some(LanguageStatus::Preview);
    omitted.probe.location = SourceLocation::new("src/unknown.py", 1, 1);

    let rendered = render(&bounded_output_with_findings(vec![selected, omitted]));

    assert!(
        rendered.contains(
            "  1 lower-priority finding(s) omitted from default human output (preview-language: 1).\n"
        ),
        "unlabeled preview remainder must not invent a language; got:\n{rendered}"
    );
    assert!(
        !rendered.contains("Python preview"),
        "unlabeled preview must not be credited as Python; got:\n{rendered}"
    );
}

/// #4395(b): two preview languages in the omitted set are counted
/// separately. Token coincidence on one language name must not hide the
/// other.
#[test]
fn hidden_line_counts_each_omitted_preview_language() {
    let mut rust = sample_finding();
    rust.id = "rust-gap".to_string();
    rust.language = Some(LanguageId::Rust);
    rust.probe.location = SourceLocation::new("src/lib.rs", 1, 1);

    let mut python = sample_finding();
    python.id = "python-gap".to_string();
    python.language = Some(LanguageId::Python);
    python.language_status = Some(LanguageStatus::Preview);
    python.probe.location = SourceLocation::new("src/a.py", 1, 1);

    let mut typescript = sample_finding();
    typescript.id = "ts-gap".to_string();
    typescript.language = Some(LanguageId::TypeScript);
    typescript.language_status = Some(LanguageStatus::Preview);
    typescript.probe.location = SourceLocation::new("src/a.ts", 1, 1);

    let rendered = render(&bounded_output_with_findings(vec![
        rust, python, typescript,
    ]));

    assert!(
        rendered.contains(
            "  2 lower-priority finding(s) omitted from default human output (TypeScript preview: 1, Python preview: 1).\n"
        ),
        "each omitted preview language must appear with its own count; got:\n{rendered}"
    );
}

/// #2103: a Rust-only run emits no per-language breakdown line, so
/// Rust-only human output stays byte-identical.
#[test]
fn render_omits_language_breakdown_for_rust_only_run() {
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            changed_rust_files: 2,
            changed_files_by_language: vec![LanguageFileCount {
                language: "rust".to_string(),
                files: 2,
            }],
            ..Summary::default()
        },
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
    };

    let rendered = render(&output);

    assert!(
        !rendered.contains("by language"),
        "Rust-only output must not contain a per-language breakdown; got:\n{rendered}"
    );
}

/// #2103: when a non-Rust adapter counted files, the breakdown line shows
/// the per-language split.
#[test]
fn render_emits_language_breakdown_when_non_rust_files_counted() {
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            changed_rust_files: 1,
            changed_files_by_language: vec![
                LanguageFileCount {
                    language: "python".to_string(),
                    files: 5,
                },
                LanguageFileCount {
                    language: "rust".to_string(),
                    files: 1,
                },
            ],
            ..Summary::default()
        },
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
    };

    let rendered = render(&output);

    assert!(
        rendered.contains("Changed file(s) by language: python = 5, rust = 1"),
        "expected per-language breakdown line; got:\n{rendered}"
    );

    let mut python_only = output;
    python_only.summary.changed_rust_files = 0;
    python_only.summary.changed_files_by_language[1].files = 0;
    let rendered = render(&python_only);
    assert!(
        rendered.contains("Changed file(s) by language: python = 5\n"),
        "zero-count languages are omitted; got:\n{rendered}"
    );

    // #10719: a routed-only entry (its adapter errored or was not
    // enabled) renders exactly like an adapter-counted one.
    python_only.summary.changed_files_by_language = vec![
        LanguageFileCount {
            language: "perl".to_string(),
            files: 1,
        },
        LanguageFileCount {
            language: "rust".to_string(),
            files: 0,
        },
    ];
    let rendered = render(&python_only);
    assert!(
        rendered.contains("Changed file(s) by language: perl = 1\n"),
        "a routed-only count renders; got:\n{rendered}"
    );
}

#[test]
fn bounded_human_output_caps_many_findings_and_reports_omitted_count() {
    let findings = (0..600)
        .map(|idx| {
            let mut finding = sample_finding();
            finding.id = format!("finding-{idx}");
            finding.probe.location.line = idx + 1;
            finding
        })
        .collect::<Vec<_>>();
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 600,
            findings: 600,
            weakly_exposed: 600,
            ..Summary::default()
        },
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
    };

    let rendered = render(&output);

    assert!(rendered.contains("Start here:"));
    assert!(rendered.contains("State: a test gap to inspect or repair"));
    assert!(rendered.contains("599 lower-priority finding(s) omitted"));
    assert!(rendered.contains("--format human-full"));
    assert!(rendered.lines().count() < 150);
    assert_eq!(rendered.matches("Static exposure").count(), 1);
}

#[test]
fn bounded_human_output_does_not_select_exposed_over_non_exposed_repair() {
    let mut exposed = sample_finding();
    exposed.id = "exposed-with-route".to_string();
    exposed.class = ExposureClass::Exposed;
    exposed.probe.location = SourceLocation::new("src/exposed.rs", 1, 1);
    exposed.confidence = 0.99;
    exposed.recommended_next_step = Some("Review the already exposed evidence.".to_string());

    let mut actionable = sample_finding();
    actionable.id = "non-exposed-with-route".to_string();
    actionable.class = ExposureClass::ReachableUnrevealed;
    actionable.probe.location = SourceLocation::new("src/actionable.rs", 9, 1);
    actionable.recommended_next_step = Some("Add the missing discriminator assertion.".to_string());

    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 2,
            findings: 2,
            exposed: 1,
            reachable_unrevealed: 1,
            ..Summary::default()
        },
        findings: vec![exposed, actionable],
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

    let rendered = render(&output);

    assert!(rendered.contains("State: a test gap to inspect or repair"));
    assert!(rendered.contains("File: src/actionable.rs:9"));
    assert!(rendered.contains("Static exposure: unrevealed (severity: "));
    assert!(!rendered.contains("File: src/exposed.rs:1"));
}

#[test]
fn bounded_human_output_reports_missing_scope_as_start_here_state() {
    let output = CheckOutput {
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
        no_scope_provided: true,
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

    let rendered = render(&output);

    assert!(rendered.contains("Start here:"));
    assert!(rendered.contains("State: nothing in scope"));
    // The triage line names the canonical pair (domain::next_action):
    // a concrete diff scope or whole-repository pilot exploration.
    assert!(rendered.contains("`ripr check --base BASE`"));
    assert!(rendered.contains("`ripr pilot --root .`"));
    assert!(rendered.contains("Nothing to check:"));
    assert!(!rendered.contains("No findings:"));
    // `Start here:` is its own paragraph, not glued to the headline: the
    // line before it is blank, and exactly one blank line separates them.
    let lines: Vec<&str> = rendered.lines().collect();
    let start = lines.iter().position(|line| *line == "Start here:");
    let before = start.and_then(|index| index.checked_sub(1));
    assert_eq!(
        before.and_then(|index| lines.get(index).copied()),
        Some(""),
        "{rendered}"
    );
    let headline = before
        .and_then(|index| index.checked_sub(1))
        .and_then(|index| lines.get(index).copied());
    assert!(
        headline.is_some_and(|line| line.starts_with("Nothing to check:")),
        "{rendered}"
    );
}

/// #14318: a trailing `Note:` after the `More:` block opens after
/// exactly one blank line, with or without a compared base.
#[test]
fn bounded_human_output_puts_one_blank_line_before_a_trailing_note() {
    for base in [None, Some("main".to_string())] {
        let output = CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.1".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("repo"),
            base,
            summary: Summary::default(),
            findings: vec![],
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: true,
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

        let rendered = render(&output);

        assert!(
            rendered.contains("--format json (machine data)\n\nNote: "),
            "{rendered}"
        );
        assert!(!rendered.contains("\n\n\n"), "{rendered}");
    }
}

#[test]
fn human_full_puts_one_blank_line_between_the_last_finding_and_a_trailing_note() {
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 1,
            findings: 1,
            no_static_path: 1,
            ..Summary::default()
        },
        findings: vec![unknown_finding()],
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
    let config = crate::config::RiprConfig::default();
    let drill_in = crate::app::FindingDrillIn::Commands(crate::app::FindingNavigation::legacy());

    for rendered in [
        render_full_with_config(&output, &config),
        super::render_full_with_config_and_navigation(&output, &config, Some(&drill_in)),
    ] {
        assert!(
            rendered.contains("\n\nNote: ripr found no static"),
            "{rendered}"
        );
        assert!(!rendered.contains("\n\n\n"), "{rendered}");
    }
}

#[test]
fn push_after_paragraph_keeps_one_blank_line_between_paragraphs() {
    let mut out = String::from("More:\n  last\n\n");
    push_after_paragraph(&mut out, "\nNote: a\n");
    assert_eq!(out, "More:\n  last\n\nNote: a\n");

    let mut out = String::from("headline\n");
    push_after_paragraph(&mut out, "\nNote: a\n");
    assert_eq!(out, "headline\n\nNote: a\n");

    let mut out = String::from("More:\n  last\n\n");
    push_after_paragraph(&mut out, "");
    assert_eq!(out, "More:\n  last\n\n");
}

/// #8165: the bounded (default) render leaks no schema token, while
/// the human-full render keeps them. Forbidden promotion terms never
/// appear in either.
#[test]
fn bounded_human_output_speaks_plain_language_only() {
    let output = bounded_output_with_findings(vec![sample_finding()]);
    let rendered = render(&output);
    for leaked in [
        "(top_gap)",
        "(missing_scope)",
        "(no_actionable_gap)",
        "(static_limited)",
        "(preview_limited)",
        "(weakly_exposed",
        "(reachable_unrevealed",
        "(no_static_path",
        "(infection_unknown",
        "(propagation_unknown",
        "(static_unknown",
        "; no_scope",
        "; complete",
        "weakly_exposed,",
        "reachable_unrevealed,",
    ] {
        assert!(
            !rendered.contains(leaked),
            "bounded output leaked schema token {leaked}:\n{rendered}"
        );
    }
    for summary in rendered.lines().filter(|line| line.starts_with("Summary:")) {
        assert!(
            !summary.contains("weakly_exposed") && !summary.contains("reachable_unrevealed"),
            "Summary leaked a schema token: {summary}"
        );
    }
    for plain in ["weak", "State: a test gap to inspect or repair"] {
        assert!(rendered.contains(plain), "missing {plain}:\n{rendered}");
    }
    let full = super::render_full_with_config(&output, &RiprConfig::default());
    assert!(
        full.contains("weakly_exposed"),
        "human-full must retain schema tokens:\n{full}"
    );
    assert!(!rendered.contains("killed") && !full.contains("killed")); // ripr-allow: static-language: control enumerates the promotion term it rejects
    assert!(!rendered.contains("survived") && !full.contains("survived")); // ripr-allow: static-language: control enumerates the promotion term it rejects
    assert!(!rendered.contains("untested") && !full.contains("untested")); // ripr-allow: static-language: control enumerates the promotion term it rejects
    assert!(!rendered.contains("proven") && !full.contains("proven")); // ripr-allow: static-language: control enumerates the promotion term it rejects
    assert!(!rendered.contains("adequate") && !full.contains("adequate")); // ripr-allow: static-language: control enumerates the promotion term it rejects
}

/// Snake_case identifiers on the bounded render that are data, not
/// renderer-controlled labels: producer prose, ids and CLI spellings
/// (RIPR-SPEC-0122 treats these as data).
fn wire_token_leaks(rendered: &str) -> Vec<String> {
    let mut leaks = Vec::new();
    for line in rendered.lines() {
        let trimmed = line.trim_start();
        if line.starts_with("root:")
            || trimmed.starts_with("ripr ")
            || trimmed.starts_with("Canonical gap:")
            || trimmed.starts_with("Related test:")
        {
            continue;
        }
        for word in line.split(|c: char| !(c.is_ascii_lowercase() || c == '_')) {
            if word.contains('_')
                && !word.starts_with('_')
                && !word.ends_with('_')
                && !leaks.iter().any(|seen: &String| seen == word)
            {
                leaks.push(word.to_string());
            }
        }
    }
    leaks
}

#[test]
fn wire_token_scan_discriminates_a_leaked_token() {
    assert!(wire_token_leaks("State: a gap to repair (top_gap)").contains(&"top_gap".into()));
    assert!(
        wire_token_leaks("Summary: 1 probe (1 weakly_exposed)").contains(&"weakly_exposed".into())
    );
    assert!(wire_token_leaks("  Static exposure: weak (severity: warning)").is_empty());
    // Data lines are carved out, not the rest of the screen.
    assert!(
        wire_token_leaks("  Related test: tests/a.rs:2 test_name\n  ripr explain probe:a_b")
            .is_empty()
    );
}

#[test]
fn bounded_render_carries_no_snake_case_wire_token_for_any_class() {
    let classes = [
        ExposureClass::Exposed,
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
        ExposureClass::NoStaticPath,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
        ExposureClass::StaticUnknown,
    ];
    for class in classes {
        // More findings than the digest shows, so the Hidden list renders.
        let findings = (0..12)
            .map(|n| {
                let mut finding = sample_finding();
                finding.class = class.clone();
                finding.id = format!("probe:sample.rs:{n}:predicate");
                finding.probe.location.line = n + 1;
                finding
            })
            .collect::<Vec<_>>();
        let rendered = render(&bounded_output_with_findings(findings));
        assert!(
            wire_token_leaks(&rendered).is_empty(),
            "{class:?}: bounded render leaked {:?}:\n{rendered}",
            wire_token_leaks(&rendered)
        );
    }
    for no_scope in [false, true] {
        let rendered = render(&empty_live_output(no_scope));
        assert!(
            wire_token_leaks(&rendered).is_empty(),
            "empty render (no_scope {no_scope}) leaked {:?}:\n{rendered}",
            wire_token_leaks(&rendered)
        );
    }
}

fn empty_live_output(no_scope_provided: bool) -> CheckOutput {
    CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: Some("main".to_string()),
        summary: Summary::default(),
        findings: vec![],
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided,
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

        analyzed_revisions: Some(crate::analysis::AnalyzedRevisions {
            base_ref: "main".to_string(),
            base_commit: Some("1a2b3c4d5e6f".to_string()),
            merge_base_commit: None,
            loaded_diff_origin: None,
            head_commit: Some("1a2b3c4d5e6f".to_string()),
            working_tree: true,
            ..Default::default()
        }),
    }
}

/// #5358: a committed-history run that left untracked files out names
/// their count and the exact repair beside `head:`. A working-tree read
/// gives a rerun that keeps its existing working-tree mode.
#[test]
fn header_names_untracked_files_left_out_of_a_committed_history_run() {
    let mut output = empty_live_output(false);
    if let Some(revisions) = output.analyzed_revisions.as_mut() {
        revisions.working_tree = false;
    }
    output.unanalyzed_working_tree = true;
    output.untracked_working_tree_source_paths =
        vec!["tests/new.rs".to_string(), "src/new.rs".to_string()];
    let rendered = render(&output);
    assert!(
        rendered.contains(
            "head: HEAD 1a2b3c4\nuntracked: 2 files not analyzed (tests/new.rs, src/new.rs); run `git add -N <paths>` for the new files, then `ripr check --worktree`"
        ),
        "{rendered}"
    );

    output.untracked_working_tree_source_paths = vec!["tests/new.rs".to_string()];
    assert!(
        render(&output).contains("untracked: 1 file not analyzed (tests/new.rs);"),
        "singular count"
    );

    // The count is the full list; the listing is capped at three names.
    output.untracked_working_tree_source_paths = (1..=5).map(|n| format!("t{n}.rs")).collect();
    assert!(
        render(&output)
            .contains("untracked: 5 files not analyzed (t1.rs, t2.rs, t3.rs and 2 more);"),
        "count must match the capped listing"
    );

    output.untracked_working_tree_source_paths = Vec::new();
    assert!(!render(&output).contains("untracked:"), "nothing left out");

    let mut worktree = empty_live_output(false);
    worktree.untracked_working_tree_source_paths = vec!["tests/new.rs".to_string()];
    assert!(
        render(&worktree).contains("untracked: 1 file not analyzed (tests/new.rs); run `git add -N <paths>` for the new files, then re-run `ripr check`"),
        "an explicit working-tree read needs the staging remedy"
    );
}

/// #20437: a working-tree read relates tests from a file Git does not hold.
/// Such a file is named as read, never as "not analyzed", beside the files
/// that really were left out. A committed read relates no such test, so its
/// header keeps one line for every untracked file.
#[test]
fn header_names_untracked_test_files_the_worktree_read_related() {
    let mut finding = sample_finding();
    finding.related_tests.push(RelatedTest {
        name: "big".to_string(),
        file: PathBuf::from("./tests/new.rs"),
        line: 3,
        oracle: Some("assert_eq!(label(11), \"huge\")".to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    });
    let mut output = empty_live_output(false);
    output.findings = vec![finding];
    output.untracked_working_tree_source_paths =
        vec!["src/extra.rs".to_string(), "tests/new.rs".to_string()];
    let rendered = render(&output);
    assert!(
        rendered.contains(
            "untracked: 1 file not analyzed (src/extra.rs); run `git add -N <paths>` for the new files, then re-run `ripr check`, or pass `--diff PATH`\nuntracked tests read: 1 file (tests/new.rs); their tests may count toward these results but Git does not hold them; run `git add <paths>` before you commit, or a committed read will not see them\n"
        ),
        "{rendered}"
    );

    // A backslash is a file-name character off Windows: `tests\new.rs` is
    // another file, and a test in `tests/new.rs` does not make it read.
    if !cfg!(windows) {
        output.untracked_working_tree_source_paths = vec!["tests\\new.rs".to_string()];
        let rendered = render(&output);
        assert!(!rendered.contains("untracked tests read"), "{rendered}");
    }

    // Every untracked file supplied a test: nothing is called not analyzed.
    output.untracked_working_tree_source_paths = vec!["tests/new.rs".to_string()];
    let rendered = render(&output);
    assert!(
        rendered.contains("untracked tests read: 1 file (tests/new.rs);"),
        "{rendered}"
    );
    assert!(
        !rendered.contains("not analyzed (tests/new.rs)"),
        "{rendered}"
    );

    // A kept test whose assertions do not observe the change was read, and
    // only "may count" is true of it.
    let new_test = output.findings[0].related_tests.len() - 1;
    output.findings[0].related_tests[new_test].miss =
        Some(crate::domain::RelatedTestMiss::AssertionNotObserving);
    let rendered = render(&output);
    assert!(
        rendered.contains(
            "untracked tests read: 1 file (tests/new.rs); their tests may count toward these results but Git"
        ),
        "{rendered}"
    );

    // An examined test with no path to the change decided nothing: its file
    // is not called read.
    output.findings[0].related_tests[new_test].miss =
        Some(crate::domain::RelatedTestMiss::NoCallPath);
    let rendered = render(&output);
    assert!(
        rendered.contains("untracked: 1 file not analyzed (tests/new.rs); run"),
        "{rendered}"
    );
    assert!(!rendered.contains("untracked tests read"), "{rendered}");

    // More related tests matched than were kept: the crediting file may be
    // one the list dropped, so nothing says the file was left out.
    output.findings[0].related_tests_matched_total = Some(12);
    let rendered = render(&output);
    assert!(
        rendered.contains(
            "untracked: 1 file not analyzed as changed code (tests/new.rs); a test there may still count toward these results, because not every related test is kept; run"
        ),
        "{rendered}"
    );
    output.findings[0].related_tests_matched_total = None;
    output.findings[0].related_tests[new_test].miss = None;

    // Control: a committed read did not read the file, whatever a finding names.
    if let Some(revisions) = output.analyzed_revisions.as_mut() {
        revisions.working_tree = false;
    }
    output.unanalyzed_working_tree = true;
    let committed = render(&output);
    assert!(
        committed.contains("untracked: 1 file not analyzed (tests/new.rs);"),
        "{committed}"
    );
    assert!(!committed.contains("untracked tests read"), "{committed}");
}

/// #20830: paths follow `--`, a long list is not spelled out on the closing
/// line, and an incomplete analysis says "not a clean result" once.
#[test]
fn closing_line_over_untracked_source_bounds_and_separates_the_paths() -> Result<(), String> {
    let mut output = empty_live_output(false);
    output.root = std::path::PathBuf::from(".");
    output.untracked_working_tree_source_paths = vec!["-x.rs".to_string()];
    let rendered = render(&output);
    assert!(
        rendered.contains(
            "Run `git --literal-pathspecs add -N -- -x.rs`, then re-run `ripr check --base main`."
        ),
        "{rendered}"
    );

    output.untracked_working_tree_source_paths = (1..=11).map(|n| format!("t{n}.rs")).collect();
    let rendered = render(&output);
    assert!(
        rendered
            .contains("Run `git --literal-pathspecs add -N -- <paths>` for the untracked files"),
        "{rendered}"
    );

    output.untracked_working_tree_source_paths = vec!["src/new.rs".to_string()];
    output.analysis_outcome = partial_outcome_output(Vec::new())?.analysis_outcome;
    let rendered = render(&output);
    assert!(
        rendered.contains(
            "No findings reported: the analysis was incomplete, so this is not a clean result. Untracked source was also not analyzed. Run `git --literal-pathspecs add -N -- src/new.rs`, then re-run `ripr check --base main`."
        ),
        "{rendered}"
    );
    let closing = rendered
        .lines()
        .find(|line| line.starts_with("No findings"))
        .ok_or("no closing line")?;
    assert_eq!(
        closing.matches("not a clean result").count(),
        1,
        "{closing}"
    );
    Ok(())
}

/// RIPR-SPEC-0116: an empty working-tree read names the
/// merge-base-to-working-tree diff, not `main...HEAD`, never offers
/// `--worktree` (already in effect), and names untracked routed files the
/// working-tree diff cannot contain. A committed-history read keeps the
/// `main...HEAD` wording, so the oracle discriminates the branch.
#[test]
fn empty_working_tree_read_describes_the_working_tree_and_names_untracked_files() {
    let mut output = empty_live_output(true);
    output.untracked_working_tree_source_paths = vec!["src/new.rs".to_string()];
    let rendered = render(&output);
    assert!(
        rendered.contains("head: working tree (HEAD 1a2b3c4 plus any uncommitted changes)\n"),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "Note: deleted files, submodule pointer changes and files ripr does not analyze are not counted, so this empty result does NOT mean no behavior changed."
        ),
        "{rendered}"
    );
    assert!(
        !rendered.contains("so there was nothing to analyze"),
        "the empty range is stated once, by the safe next action: {rendered}"
    );
    assert!(
        rendered.contains(
            "Safe next action: run `git add -N <paths>` for the new files, then re-run `ripr check`"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains("untracked: 1 file not analyzed (src/new.rs)"),
        "{rendered}"
    );
    assert!(!rendered.contains("main...HEAD"), "{rendered}");
    assert!(!rendered.contains("`--worktree`"), "{rendered}");

    let mut committed = empty_live_output(true);
    if let Some(revisions) = committed.analyzed_revisions.as_mut() {
        revisions.working_tree = false;
    }
    committed.untracked_working_tree_source_paths = vec!["src/new.rs".to_string()];
    let committed_rendered = render(&committed);
    assert!(
        committed_rendered.contains("does NOT mean no behavior changed"),
        "{committed_rendered}"
    );
    assert!(
        !committed_rendered.contains("so there was nothing to analyze"),
        "{committed_rendered}"
    );
    assert!(
        committed_rendered.contains("add `--worktree` to include uncommitted tracked edits"),
        "{committed_rendered}"
    );
    assert!(
        !committed_rendered.contains("not in the working-tree diff"),
        "{committed_rendered}"
    );
}

/// A candidate-tree subject has no live revisions; the header names its
/// two trees from the outcome identity.
#[test]
fn candidate_tree_header_names_base_and_candidate_trees() -> Result<(), String> {
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisOutcome, AnalysisOutcomeCounts, AnalysisOutcomeKind,
        GitCandidateSubjectIdentity,
    };
    let mut output = empty_live_output(false);
    output.base = None;
    output.analyzed_revisions = None;
    output.analysis_outcome = Some(AnalysisOutcome::new(
        AnalysisOutcomeKind::CompleteNoFindings,
        AnalysisIdentity {
            git_candidate_subject: Some(GitCandidateSubjectIdentity {
                subject_kind: "tree_to_tree".to_string(),
                base_tree: "aaaaaaa1111111".to_string(),
                candidate_tree: "bbbbbbb2222222".to_string(),
                diff_identity: "sha256:00".to_string(),
            }),
            ..AnalysisIdentity::default()
        },
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 1,
            candidate_line_count: 1,
            probe_count: 1,
            finding_count: 0,
        },
        Vec::new(),
    )?);
    let rendered = render(&output);
    assert!(
        rendered.contains("root: repo\nbase: tree aaaaaaa\nhead: candidate tree bbbbbbb\n"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn bounded_human_output_keeps_preview_language_in_preview_limited_state() {
    let mut finding = sample_finding();
    finding.language = Some(LanguageId::TypeScript);
    finding.language_status = Some(LanguageStatus::Preview);
    finding.recommended_next_step = Some("Add a TypeScript preview repair.".to_string());
    finding
        .evidence
        .push("suggested_verify_command: npm test -- pricing".to_string());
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
            findings: 1,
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
    };

    let rendered = render(&output);

    assert!(rendered.contains("State: preview language, advisory only"));
    assert!(rendered.contains("preview-language evidence is advisory"));
    assert!(!rendered.contains("State: a test gap to inspect or repair"));
}

// #2273: an `exposed` finding can carry an observation rationale (not a
// missing discriminator) in `missing`; the digest label must reflect the
// discriminator state instead of contradicting the class.
#[test]
fn digest_labels_observation_rationale_as_observed_advisory_for_exposed() {
    let mut finding = sample_finding();
    finding.class = ExposureClass::Exposed;
    finding.missing = vec![
        "Related test reaches `applyDiscount` with an `exact_value` oracle; behavior observed."
            .to_string(),
    ];

    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );

    assert!(
        digest.contains("  Check (observed, advisory): Related test reaches `applyDiscount`"),
        "expected observed-advisory label in digest; got:\n{digest}"
    );
    assert!(
        !digest.contains("Missing check:"),
        "exposed digest must not claim a missing discriminator; got:\n{digest}"
    );
    assert!(
        !digest.contains("Discriminator (observed"),
        "the observed-evidence label must use plain words; got:\n{digest}"
    );
}

// #7071: a proximity-only weak finding whose reach witness ripr could
// not trace renders its limit as an analyzer limit with no test route.
#[test]
fn untraced_reach_weak_finding_renders_an_analyzer_limit() {
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.stop_reasons = vec![crate::domain::StopReason::MacroReachUnresolved];
    finding.static_limit_kind = Some(crate::domain::StaticLimitKind::RustMacroReachUnresolved);
    finding.missing = vec![
        crate::domain::StaticLimitKind::RustMacroReachUnresolved
            .describe()
            .to_string(),
    ];
    finding.activation.missing_discriminators = Vec::new();
    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );
    assert!(
        digest.contains("  Analyzer limit: A test may reach"),
        "{digest}"
    );
    assert!(!digest.contains("Missing check"), "{digest}");
    // The same class without the reach stop reason keeps the gap label.
    finding.stop_reasons.clear();
    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );
    assert!(digest.contains("  Missing check:"), "{digest}");
}

// #9033: a `no_static_path` finding's Evidence block already says
// `reach no`, `observation no` and `discriminator no`; the Weakness list
// and the digest pointer must not restate them as more problems, but must
// keep a distinct entry, and a stage that does not read `no` keeps its
// entry. Other classes keep every entry.
#[test]
fn no_static_path_weakness_list_drops_restated_evidence() -> Result<(), String> {
    let restated = [
        "No static test path reaches the changed owner",
        "No relevant oracle was detected",
        "No strong discriminator was detected",
    ];
    let distinct = "No detected boundary input for the changed predicate";
    let mut finding = sample_finding();
    finding.missing = restated
        .iter()
        .chain(std::iter::once(&distinct))
        .map(|line| (*line).to_string())
        .collect();
    finding.activation.missing_discriminators.clear();
    finding.class = ExposureClass::NoStaticPath;
    let no = |summary: &str| stage(StageState::No, Confidence::Low, summary);
    finding.ripr.reach = no("No static test path found for the changed owner");
    finding.ripr.reveal.observe = no("No reachable test oracle found");
    finding.ripr.reveal.discriminate = no("No assertion can discriminate");
    // Fixture construction: the Evidence block prints all three stages.
    let full = render_finding(&finding);
    for line in [
        "  - reach no: ",
        "  - observation no: ",
        "  - discriminator no: ",
    ] {
        if !full.contains(line) {
            return Err(format!("fixture lost its evidence line {line:?}:\n{full}"));
        }
    }
    let lines = super::evidence_lines::weakness_lines(&finding);
    assert_eq!(lines, vec![distinct.to_string()], "{lines:?}");
    if full.contains("  - No relevant oracle was detected")
        || full.contains("  - No static test path reaches the changed owner")
    {
        return Err(format!(
            "rendered Weakness list kept a restatement:\n{full}"
        ));
    }
    // The digest pointer names an entry the Weakness list still shows.
    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );
    if !digest.contains(&format!("  Missing check: {distinct}")) {
        return Err(format!("digest names a dropped entry:\n{digest}"));
    }

    // A typed static limitation is the analyzer naming what it could not
    // bind, so the digest labels it as an analyzer limit.
    let mut limited = finding.clone();
    limited.missing = vec![
        "Typed static limitation (wrapper_error_binding_unresolved): the wrapper error conversion's variant binding is not statically established".to_string(),
    ];
    limited.activation.missing_discriminators.clear();
    let digest = super::sections::render_finding_digest_with_config(
        &limited,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );
    if !digest.contains("  Analyzer limit: Typed static limitation (") {
        return Err(format!("typed limitation lost its label:\n{digest}"));
    }

    // A stage that is not `no` keeps its entry.
    finding.ripr.reveal.observe = stage(StageState::Unknown, Confidence::Low, "unknown");
    let lines = super::evidence_lines::weakness_lines(&finding);
    if !lines
        .iter()
        .any(|line| line == "No relevant oracle was detected")
    {
        return Err(format!("an unknown observation lost its entry: {lines:?}"));
    }

    // Other classes keep every entry.
    finding.class = ExposureClass::ReachableUnrevealed;
    let lines = super::evidence_lines::weakness_lines(&finding);
    assert_eq!(lines.len(), 4, "other classes keep every entry: {lines:?}");
    Ok(())
}

// #3317 follow-up (RIPR-SPEC-0162): the why-hint must not assert the
// propagation the class marks unknown, and unknown-class limitation
// prose renders under the Analyzer limit label — while a real
// missing discriminator keeps its own label.
#[test]
fn digest_window_skips_a_stage_detail_that_repeats_the_missing_line() -> Result<(), String> {
    // #14308: the infection detail restates the Missing check value word
    // for word; the window shows the fact once and the next detail instead.
    let mut finding = sample_finding();
    finding.class = ExposureClass::InfectionUnknown;
    let repeated =
        "Changed boundary input is unresolved, so ripr cannot establish the boundary inputs";
    finding.ripr.infect = stage(StageState::Unknown, Confidence::Low, repeated);
    finding.missing = vec![format!("{repeated}.")];
    finding.activation.missing_discriminators = Vec::new();
    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );
    if digest.matches(repeated).count() != 1 {
        return Err(format!("the repeated sentence must render once:\n{digest}"));
    }
    if digest.contains("    - infection unknown:") {
        return Err(format!(
            "the restating detail must leave the window:\n{digest}"
        ));
    }
    if !digest.contains("    - reach ") {
        return Err(format!("the window keeps the other details:\n{digest}"));
    }
    // Control: a detail that differs keeps its slot.
    finding.missing = vec!["Some other missing evidence".to_string()];
    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );
    if !digest.contains("    - infection unknown:") && !digest.contains("more detail line") {
        return Err(format!("a distinct detail must stay reachable:\n{digest}"));
    }
    Ok(())
}

#[test]
fn propagation_unknown_wording_is_honest() -> Result<(), String> {
    let mut finding = sample_finding();
    finding.class = ExposureClass::PropagationUnknown;
    finding.ripr.propagate = stage(
        StageState::Unknown,
        Confidence::Low,
        "Propagation is not statically obvious from syntax-first analysis",
    );
    finding.missing =
        vec!["No clear propagation path from changed behavior to an observable sink".to_string()];
    finding.activation.missing_discriminators = Vec::new();
    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );
    // The Why hint and the Analyzer limit line carry the same plain
    // sentence here, so the digest states it once, under the limit label.
    let honest = "ripr could not follow the changed value to something a test can check (a return value or side effect)";
    if digest.matches(honest).count() != 1 || digest.contains("Why unknown:") {
        return Err(format!(
            "the honest limit must render exactly once, without a Why restatement:
{digest}"
        ));
    }
    if digest.contains("the change propagates but") {
        return Err(format!(
            "the hint must not assert the propagation the class marks unknown:
{digest}"
        ));
    }
    if !digest.contains(
        "  Analyzer limit: ripr could not follow the changed value to something a test can check",
    ) {
        return Err(format!(
            "analyzer-limit label missing:
{digest}"
        ));
    }
    // A real missing discriminator keeps the discriminator label even
    // on the unknown classes. #4320: the digest discloses the window —
    // the full Weakness section here carries two entries.
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "end == start".to_string(),
        reason: "no related test call uses end equal to start".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }];
    finding.missing = vec!["No strong discriminator was detected".to_string()];
    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );
    if !digest.contains("  Missing check (1 of 2): No strong assertion was detected") {
        return Err(format!(
            "a finding with a real missing discriminator keeps its label:
{digest}"
        ));
    }
    Ok(())
}

// #7003: a seam-wrapped finding whose related tests are all
// `SeamCalleeCall` reports reach weak — and the digest hint must agree
// with that reach line instead of claiming a reaching test.
#[test]
fn digest_hint_for_callee_only_finding_names_no_reaching_test() {
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.ripr = RiprEvidence {
        reach: stage(
            StageState::Weak,
            Confidence::Low,
            &format!("{CALLEE_ONLY_REACH_PREFIX}: observes_callee_outcome"),
        ),
        infect: stage(StageState::Yes, Confidence::High, "boundary input present"),
        propagate: stage(StageState::Weak, Confidence::Medium, "boxed error channel"),
        reveal: RevealEvidence {
            observe: stage(StageState::Yes, Confidence::High, "observed"),
            discriminate: stage(
                StageState::Weak,
                Confidence::Low,
                "variant identity unconfirmed",
            ),
        },
    };

    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );

    assert!(
        digest.contains("  Why weak: no test is seen calling this change"),
        "callee-only digest must carry the no-calling-test hint; got:\n{digest}"
    );
    assert!(
        !digest
            .lines()
            .any(|line| line.trim_start().starts_with("Why ")
                && line.contains("reaches this change")),
        "no rendered hint may claim a reaching test for a callee-only finding; got:\n{digest}"
    );
}

#[test]
fn digest_keeps_missing_discriminator_label_for_non_exposed_classes() {
    for class in [
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
        ExposureClass::NoStaticPath,
        ExposureClass::StaticUnknown,
    ] {
        let mut finding = sample_finding();
        finding.class = class;
        finding.missing = vec!["missing strong oracle".to_string()];

        let digest = super::sections::render_finding_digest_with_config(
            &finding,
            &crate::config::RiprConfig::default(),
            Path::new("."),
            &[],
        );

        assert!(
            digest.contains("  Missing check (1 of 2): missing strong oracle"),
            "expected missing-discriminator label for {:?}; got:\n{digest}",
            finding.class
        );
        assert!(
            !digest.contains("Check (observed, advisory)"),
            "non-exposed digest must not use the observed-advisory label; got:\n{digest}"
        );
    }
}

/// RIPR-SPEC-0122: the digest line carries the discriminator value alone.
/// `decision.rs` builds value-shaped entries as
/// `Missing check value: <value>`, which the renderer used to print
/// verbatim under its own label, producing
/// `Missing discriminator: Missing check value: X`.
#[test]
fn digest_missing_discriminator_line_does_not_restate_its_label() {
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.missing = vec![format!(
        "{MISSING_DISCRIMINATOR_VALUE_PREFIX}AuthError::RevokedToken"
    )];

    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );

    assert!(
        digest.contains("  Missing check (1 of 2): AuthError::RevokedToken\n"),
        "digest must print the value alone and disclose the window; got:\n{digest}"
    );
    assert!(
        !digest.contains("Missing check: Missing discriminator"),
        "digest must not restate its own label; got:\n{digest}"
    );
}

/// The same field also carries prose entries, which have no value prefix
/// and must survive the strip untouched.
#[test]
fn digest_missing_discriminator_line_keeps_prose_entries_verbatim() {
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.missing = vec!["No strong discriminator was detected".to_string()];

    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );

    assert!(
        digest.contains("  Missing check (1 of 2): No strong assertion was detected\n"),
        "prose entries must render unchanged; got:\n{digest}"
    );
}

/// #13037: a weak finding whose next step says a related test already has
/// an exact assertion must not also say "No strong assertion was detected";
/// the default line names the missing link instead, while a finding with no
/// such next step keeps the fixed wording.
#[test]
fn digest_missing_line_does_not_contradict_an_exact_assertion_next_step() {
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.missing = vec!["No strong discriminator was detected".to_string()];
    finding.recommended_next_step = Some(
        "The related test `t` already has an exact assertion; this does not establish observation of the returned value."
            .to_string(),
    );
    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );
    assert!(
        digest.contains("No assertion was tied to the changed value"),
        "{digest}"
    );
    assert!(
        !digest.contains("No strong assertion was detected"),
        "{digest}"
    );

    // #15274: the changed-error entry contradicts only the step that says the
    // changed error itself is already asserted.
    finding.missing = vec!["No exact error variant discriminator was detected".to_string()];
    for (step, missing) in [
        (
            "The related test `t` already asserts an exact value, `Err(E::V)`, which this line returns, but ripr could not confirm that this line returned it there.",
            "No assertion was tied to the changed value",
        ),
        (
            "The related test `t` already asserts an exact value; the gap is not the assertion shape.",
            "No assertion of the exact error variant was detected",
        ),
    ] {
        finding.recommended_next_step = Some(step.to_string());
        let error = super::sections::render_finding_digest_with_config(
            &finding,
            &crate::config::RiprConfig::default(),
            Path::new("."),
            std::slice::from_ref(&finding),
        );
        assert!(error.contains(&format!(": {missing}\n")), "{error}");
    }

    finding.missing = vec!["No strong discriminator was detected".to_string()];
    finding.recommended_next_step = Some("Add a boundary test.".to_string());
    let plain = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );
    assert!(
        plain.contains("No strong assertion was detected"),
        "{plain}"
    );
}

/// #10691: the default text names the classifier's "nothing strong notices
/// this" entry and the catch-all change type in plain words, while the
/// producer's wording stays in `missing` (JSON, `human-full`) and every
/// other change type keeps its stable token.
#[test]
fn default_text_plain_words_cover_only_the_two_fixed_forms() {
    use crate::domain::ProbeFamily;
    assert_eq!(
        super::evidence_lines::plain_default_missing("No strong discriminator was detected"),
        "No strong assertion was detected"
    );
    // #11619: the error-path entry and the TypeScript and Python adapter
    // advice say what a test asserts on the default screen.
    assert_eq!(
        super::evidence_lines::plain_default_missing(
            "No exact error variant discriminator was detected"
        ),
        "No assertion of the exact error variant was detected"
    );
    assert_eq!(
        super::evidence_lines::plain_default_missing(
            "replace or augment the truthiness check with an exact-value assertion for the changed discriminator before routing"
        ),
        "replace or augment the truthiness check with an exact-value assertion for the changed value before routing"
    );
    assert_eq!(
        super::evidence_lines::plain_default_missing(
            "cannot inspect the helper body or determine whether it already observes the changed discriminator."
        ),
        "cannot inspect the helper body or determine whether it already checks the changed value."
    );
    assert_eq!(
        super::evidence_lines::plain_default_missing(
            "cannot prove whether the generated cases include the changed discriminator."
        ),
        "cannot prove whether the generated cases include the changed value."
    );
    assert_eq!(
        super::evidence_lines::plain_default_missing(
            "No exact error variant discriminator was detected"
        ),
        "No assertion of the exact error variant was detected"
    );
    assert_eq!(
        super::evidence_lines::plain_default_missing("Missing check value: 100"),
        "Missing check value: 100",
        "other entries are not this fixed form"
    );
    assert_eq!(
        super::evidence_lines::plain_probe_family(&ProbeFamily::StaticUnknown),
        "unclear"
    );
    assert_eq!(
        super::evidence_lines::plain_probe_family(&ProbeFamily::ReturnValue),
        "return_value"
    );
    assert_eq!(ProbeFamily::StaticUnknown.as_str(), "static_unknown");
}

/// A prose entry past the line budget used to hard-cut at 180 characters
/// with only an ellipsis for company — the old TypeScript preview card
/// ended "but helper-derived…" mid-thought, and the reader had no pointer
/// to the rest. The digest wraps like the next-step line so the
/// operative tail survives.
#[test]
fn digest_missing_discriminator_prose_wraps_instead_of_truncating() {
    let mut finding = sample_finding();
    finding.class = ExposureClass::NoStaticPath;
    let prose = "No trusted TypeScript module-initializer observer for `x42`. Direct \
                     `expect(IMPORTED_CONST)...` and `expect(namespace.EXPORT)...` observers \
                     are supported, but helper-derived values, shadowed aliases, dynamic \
                     initialization, and non-expect references stay advisory in preview."
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    finding.missing = vec![prose.clone()];

    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );

    // The wrap point depends on the label width, so compare the prose
    // with whitespace collapsed.
    let collapsed = digest.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        collapsed.contains("stay advisory in preview"),
        "the operative tail must survive in the digest; got:\n{digest}"
    );
    assert!(
        !digest.contains('…'),
        "the digest must not clip the prose mid-word; got:\n{digest}"
    );
    assert!(
        digest.lines().any(|line| {
            line.starts_with("  Missing check")
                && line.contains(": No trusted TypeScript module-initializer")
        }),
        "the label line leads the wrapped prose; got:\n{digest}"
    );
    assert!(
        digest
            .lines()
            .any(|line| line.starts_with("    ") && line.contains("advisory in preview")),
        "wrapped prose continues on an indented line; got:\n{digest}"
    );
}

#[test]
fn digest_surfaces_preview_language_metadata() {
    let mut finding = sample_finding();
    finding.language = Some(LanguageId::Python);
    finding.language_status = Some(LanguageStatus::Preview);

    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );

    assert!(digest.contains("  Language: python\n"), "digest:\n{digest}");
    assert!(
        digest.contains("  Language status: preview\n"),
        "digest:\n{digest}"
    );
}

#[test]
fn digest_omits_stable_rust_language_metadata() {
    let mut finding = sample_finding();
    finding.language = Some(LanguageId::Rust);
    finding.language_status = Some(LanguageStatus::Stable);

    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );

    assert!(!digest.contains("  Language:"), "digest:\n{digest}");
}

// #2273 / #4216: the preview_limited safe next action distinguishes a
// complete-but-advisory repair packet (shared validator authority) from a
// packet the validator kept closed. A closed packet gets a terminal line
// that quotes the validator's `why_not_actionable` verbatim and names the
// manual step, never "complete the missing repair-packet fields", which
// the operator cannot supply.
#[test]
fn preview_limited_safe_action_names_terminal_manual_step_for_closed_packet() -> Result<(), String>
{
    let finding = typescript_preview_finding(false);
    let why = crate::output::preview_actionability::preview_actionability_for(&finding)
        .filter(|actionability| !actionability.repair_packet_ready)
        .ok_or_else(|| "fixture must project a closed packet".to_string())?
        .why_not_actionable;
    let output = single_finding_output(finding);

    let rendered = render(&output);

    assert!(rendered.contains("State: preview language, advisory only"));
    let expected = format!(
        "  Safe next action: add or strengthen a test by hand, then rerun `ripr check`. No repair is started for this finding ({}): `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it\n",
        super::sections::one_line(&why)
    );
    assert!(rendered.contains(&expected), "{rendered}");
    assert!(!rendered.contains("complete the missing repair-packet fields"));
    assert!(!rendered.contains("the repair packet is complete but remains advisory"));
    Ok(())
}

// #8630: named limitations refuse packet projection before validation.
// Internal missing fields are not operator inputs, even for a weak class.
#[test]
fn preview_limited_named_limitation_has_terminal_observation_check() -> Result<(), String> {
    const WHY: &str = "typescript_dynamic_assertion_unresolved — the expected value comes from a helper the adapter cannot resolve";
    for language in [LanguageId::TypeScript, LanguageId::JavaScript] {
        for class in [
            ExposureClass::WeaklyExposed,
            ExposureClass::ReachableUnrevealed,
            ExposureClass::NoStaticPath,
            ExposureClass::StaticUnknown,
            ExposureClass::InfectionUnknown,
            ExposureClass::PropagationUnknown,
        ] {
            for missing_fields in [false, true] {
                let mut finding = typescript_preview_finding(true);
                finding.language = Some(language);
                finding.class = class.clone();
                finding.evidence.push(
                    "typescript_limitation: typescript_dynamic_assertion_unresolved".to_string(),
                );
                finding
                    .evidence
                    .push(format!("typescript_limitation_why: {WHY}"));
                if !missing_fields {
                    finding
                        .evidence
                        .retain(|line| !line.starts_with("missing_actionability_fields: "));
                }
                let actionability =
                    crate::output::preview_actionability::preview_actionability_for(&finding)
                        .ok_or_else(|| "fixture must project preview actionability".to_string())?;
                assert!(!actionability.repair_packet_ready, "{language:?} {class:?}");
                assert_eq!(
                    !actionability.missing_actionability_fields.is_empty(),
                    missing_fields,
                    "fixture must exercise the intended missing-field state"
                );
                assert!(
                    crate::output::typescript_packet_projection::typescript_gap_record_for(
                        &finding
                    )
                    .is_none(),
                    "named limitation must withhold the repair record"
                );
                let rendered = render(&single_finding_output(finding));
                let line = rendered
                    .lines()
                    .find(|line| line.starts_with("  Safe next action:"))
                    .ok_or_else(|| format!("missing safe action:\n{rendered}"))?;
                assert!(line.contains(WHY), "producer reason was lost: {line}");
                assert!(
                    line.contains(
                        "`ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it"
                    ),
                    "closed route must be explicit: {line}"
                );
                assert!(
                    line.starts_with(
                        "  Safe next action: check by hand whether a test observes this change, then rerun `ripr check`. "
                    ),
                    "limitation must name a manual observation check: {line}"
                );
                for misleading in [
                    "complete the missing",
                    "resolve the limitation",
                    "add or strengthen a test",
                ] {
                    assert!(!line.contains(misleading), "{line}");
                }
            }
        }
    }
    Ok(())
}

// #4216 review: an unknown-class closed packet (for example a Bun-bridge
// cross-language visibility limit: StaticUnknown, no static_limit_kind,
// missing fields present), or a missing static path, is not a known weak
// test. The manual step is the Python static-limit check, not a test edit.
// A long validator reason is bounded; the routing and manual-step parts
// stay whole.
#[test]
fn preview_limited_closed_packet_missing_path_or_unknown_class_asks_for_manual_check() {
    for class in [
        ExposureClass::NoStaticPath,
        ExposureClass::StaticUnknown,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
    ] {
        let mut finding = typescript_preview_finding(false);
        finding.class = class.clone();
        finding
            .evidence
            .retain(|line| !line.starts_with("why_not_actionable: "));
        finding.evidence.push(format!(
            "why_not_actionable: Bun bridge visibility limit {}",
            "x".repeat(400)
        ));
        let output = single_finding_output(finding);

        let rendered = render(&output);

        let line = rendered
            .lines()
            .find(|line| line.starts_with("  Safe next action:"))
            .unwrap_or_default();
        assert!(
            line.starts_with(
                "  Safe next action: check by hand whether a test observes this change, then rerun `ripr check`. No repair is started for this finding ("
            ) && line.ends_with(
                "…): `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it"
            ),
            "{class:?}: {line}"
        );
        assert!(!line.contains("add or strengthen a test"), "{line}");
        assert!(
            !line.contains(&"x".repeat(200)),
            "reason must be bounded: {line}"
        );
    }
}

// #4216: a long generic preamble must not crowd out the validator's
// specific cause under the line budget; the cause is what the user acts on.
#[test]
fn preview_limited_closed_packet_shows_validator_cause_over_preamble() {
    let mut finding = typescript_preview_finding(false);
    finding
        .evidence
        .retain(|line| !line.starts_with("why_not_actionable: "));
    finding.evidence.push(format!(
        "why_not_actionable: generic preamble {}; validator: boundary constant `DISCOUNT_THRESHOLD` is unresolved",
        "p".repeat(300)
    ));
    let output = single_finding_output(finding);

    let rendered = render(&output);

    let line = rendered
        .lines()
        .find(|line| line.starts_with("  Safe next action:"))
        .unwrap_or_default();
    assert!(
        line.contains("(boundary constant `DISCOUNT_THRESHOLD` is unresolved)"),
        "{line}"
    );
    assert!(!line.contains("generic preamble"), "{line}");

    // The fixed eligibility phrase after `validator: ` is dropped too, so
    // the remedy survives the line budget.
    let mut finding = typescript_preview_finding(false);
    finding
        .evidence
        .retain(|line| !line.starts_with("why_not_actionable: "));
    finding.evidence.push(
        "why_not_actionable: generic preamble; validator: is not agent-packet eligible: observed call input `login('alice')` does not reach the missing discriminator `user.length == 3`; derive an input that hits the boundary"
            .to_string(),
    );
    let rendered = render(&single_finding_output(finding));
    let line = rendered
        .lines()
        .find(|line| line.starts_with("  Safe next action:"))
        .unwrap_or_default();
    assert!(
        line.contains("(observed call input `login('alice')` does not reach"),
        "{line}"
    );
    assert!(
        line.contains("derive an input that hits the boundary"),
        "{line}"
    );
    assert!(!line.contains("is not agent-packet eligible"), "{line}");
}

// #4216: an exposed TypeScript preview finding has nothing to repair; its
// safe action matches the Python exposed wording, not the packet lines.
#[test]
fn preview_limited_safe_action_says_no_repair_for_exposed_typescript() {
    let mut finding = typescript_preview_finding(false);
    finding.class = ExposureClass::Exposed;
    let output = single_finding_output(finding.clone());

    let rendered = render(&output);

    assert!(
        rendered.contains("State: preview language, advisory only"),
        "{rendered}"
    );
    assert!(rendered.contains(
        "  Safe next action: preview-language evidence is advisory; a related test appears to observe this change, so there is no repair to make; verify independently before relying on it\n"
    ), "{rendered}");
    assert!(!rendered.contains("complete the missing repair-packet fields"));
    assert!(!rendered.contains("No repair is started for this finding"));

    // A named limitation must not hide the already-observed control
    // behind the manual-inspection branch (#8630).
    finding
        .evidence
        .push("typescript_limitation: typescript_dynamic_assertion_unresolved".to_string());
    finding.evidence.push(
        "typescript_limitation_why: typescript_dynamic_assertion_unresolved — an additional assertion is opaque".to_string(),
    );
    let rendered = render(&single_finding_output(finding));
    assert!(
        rendered.contains("so there is no repair to make"),
        "{rendered}"
    );
    assert!(
        !rendered.contains("check by hand whether a test observes"),
        "{rendered}"
    );
}

#[test]
fn preview_limited_safe_action_names_complete_but_advisory_packet() {
    let finding = typescript_preview_finding(true);
    let output = single_finding_output(finding);

    let rendered = render(&output);

    assert!(rendered.contains("State: preview language, advisory only"));
    // The complete packet names its own action, test file, and verify
    // command instead of a bare "verify independently" with no route.
    assert!(
        rendered.contains(
            "  Safe next action: preview-language evidence is advisory; the repair packet is complete: in `tests/discount.test.ts`, add a focused assertion for the missing check `amount == threshold`, shaped like `expect(result).toBe(expected)`; run `jest tests/discount.test.ts`, then rerun `ripr check`\n"
        ),
        "{rendered}"
    );
    assert!(!rendered.contains("verify independently before acting"));
    assert!(!rendered.contains("complete the missing repair-packet fields before acting"));
}

// #2273 (coderabbit thread on #2272): a packet that is blocked with no
// missing actionability fields AND a structured static-limit kind is held
// by the named limitation — the safe action must not tell the operator to
// complete absent fields.
#[test]
fn preview_limited_safe_action_names_limitation_block_when_no_fields_missing() {
    let mut finding = typescript_preview_finding(false);
    finding
        .evidence
        .retain(|line| !line.starts_with("missing_actionability_fields: "));
    finding.static_limit_kind = Some(crate::domain::StaticLimitKind::MockedModule);
    let output = single_finding_output(finding);

    let rendered = render(&output);

    assert!(rendered.contains("State: preview language, advisory only"));
    assert!(rendered.contains(
        "  Safe next action: preview-language evidence is advisory; a named analysis limit, not a missing field, keeps this finding from a repair packet; follow the Next step below by hand, then rerun `ripr check`\n"
    ));
    assert!(!rendered.contains("complete the missing repair-packet fields before acting"));
    assert!(!rendered.contains("the repair packet is complete but remains advisory"));
}

// #17693: a TypeScript limit raised from the changed production code is not
// cleared by a test change, so the triage line must not say "rerun". A
// test-side kind (MockedModule above) keeps the rerun wording.
#[test]
fn preview_limited_safe_action_says_test_cannot_clear_production_side_limit() {
    let mut finding = typescript_preview_finding(false);
    finding
        .evidence
        .retain(|line| !line.starts_with("missing_actionability_fields: "));
    finding.static_limit_kind = Some(crate::domain::StaticLimitKind::DynamicDispatch);
    let rendered = render(&single_finding_output(finding));

    assert!(rendered.contains(
        "  Safe next action: preview-language evidence is advisory; the repair packet is blocked by a named static limitation that comes from the changed production code, so a test change will not clear it; check the changed behavior by hand\n"
    ), "{rendered}");
    assert!(!rendered.contains("resolve the limitation and rerun preview evidence"));
}

// Guard against over-crediting the limitation arm: the same blocked
// packet WITHOUT a structured static-limit kind is not framed as a named
// limitation; it gets the terminal closed-packet line (e.g. a strong-oracle
// preview finding whose packet simply lacks projected contract fields).
#[test]
fn preview_limited_safe_action_uses_closed_packet_line_without_static_limit_kind() {
    let mut finding = typescript_preview_finding(false);
    finding
        .evidence
        .retain(|line| !line.starts_with("missing_actionability_fields: "));
    let output = single_finding_output(finding);

    let rendered = render(&output);

    assert!(rendered.contains("State: preview language, advisory only"));
    assert!(
        rendered.contains("then rerun `ripr check`. No repair is started for this finding ("),
        "{rendered}"
    );
    assert!(!rendered.contains("a named analysis limit, not a missing field"));
    assert!(!rendered.contains("complete the missing repair-packet fields"));
}

// #4216 row 1: a Python preview finding that no test reaches has no
// repair card and no test to strengthen; the safe action says so and
// names the manual step, never "complete the missing fields".
/// #21212: a preview finding of an unknown class says that ripr could not
/// decide, as a Rust one does. A decided preview finding keeps the short note.
#[test]
fn an_undecided_preview_finding_says_ripr_cannot_tell() {
    let undecided = "  State: ripr cannot tell from reading the code whether tests would notice this (preview language, advisory only)\n";
    let decided = "  State: preview language, advisory only\n";
    for language in [
        LanguageId::Python,
        LanguageId::TypeScript,
        LanguageId::JavaScript,
    ] {
        for (class, state) in [
            (ExposureClass::StaticUnknown, undecided),
            (ExposureClass::InfectionUnknown, undecided),
            (ExposureClass::PropagationUnknown, undecided),
            (ExposureClass::WeaklyExposed, decided),
            (ExposureClass::ReachableUnrevealed, decided),
            (ExposureClass::NoStaticPath, decided),
        ] {
            let mut finding = typescript_preview_finding(false);
            finding.language = Some(language);
            finding.class = class.clone();
            let rendered = render(&single_finding_output(finding));
            assert!(
                rendered.contains(state),
                "{language:?} {class:?}: {rendered}"
            );
        }
    }
}

#[test]
fn preview_limited_python_no_static_path_names_untested_code() {
    let mut finding = unknown_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.language = Some(LanguageId::Python);
    finding.language_status = Some(LanguageStatus::Preview);
    finding.probe.location = SourceLocation::new("pricing/__init__.py", 11, 1);
    let output = single_finding_output(finding);

    let rendered = render(&output);

    assert!(
        rendered.contains("State: preview language, advisory only"),
        "{rendered}"
    );
    assert!(rendered.contains(
        "  Safe next action: check whether an existing test already runs it, and add one that calls it only if none does, then rerun `ripr check`. No repair is started for this finding (ripr found no Python test that reaches this code): `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it\n"
    ), "{rendered}");
    assert!(!rendered.contains("complete the missing repair-packet fields"));
}

/// #5531: a repo-scoped Python finding with no repair card is held by the
/// missing repo-mode repair_routing cell, so the safe action says that
/// (registry-derived) instead of blaming test placement; the diff-mode
/// control keeps the placement reason byte-for-byte.
#[test]
fn repo_scoped_python_no_card_names_scope_not_placement() {
    let mut diff = python_preview_finding(5, false);
    diff.activation.missing_discriminators.clear();
    let mut with_disc = diff.clone();
    with_disc.activation.missing_discriminators = vec![crate::domain::MissingDiscriminatorFact {
        value: "amount == 100".to_string(),
        reason: "boundary".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }];
    assert!(crate::output::python_repair_card::python_repair_card(&diff).is_none());
    let scope_reason =
        "repo-mode findings have no repair routing (python/any/repo/repair_routing is not_proven)";
    for diff_finding in [diff, with_disc] {
        let placement = render(&single_finding_output(diff_finding.clone()));
        assert!(!placement.contains(scope_reason), "{placement}");
        let mut repo = diff_finding;
        repo.mark_repo_scoped();
        let rendered = render(&single_finding_output(repo));
        assert!(
            rendered.contains(&format!(
                "No repair is started for this finding ({scope_reason}):"
            )),
            "{rendered}"
        );
        assert!(!rendered.contains("test placement or related-test evidence is incomplete"));
        assert!(!rendered.contains("names no concrete missing check"));
    }
    // Diff-mode placement text is unchanged.
    let mut placed = python_preview_finding(5, false);
    placed.activation.missing_discriminators = vec![crate::domain::MissingDiscriminatorFact {
        value: "amount == 100".to_string(),
        reason: "boundary".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }];
    assert!(render(&single_finding_output(placed)).contains(
        "No repair is started for this finding (its test placement or related-test evidence is incomplete)"
    ));
}

/// #5531: a contradictory Python finding (typed `Diff` plus the legacy
/// `analysis_scope: repo` evidence line) fails closed in the capability
/// gate and must not borrow the scope reason: the typed scope selects it.
#[test]
fn contradictory_python_finding_does_not_get_scope_reason() {
    let mut finding = python_preview_finding(5, false);
    finding
        .evidence
        .push(ripr_contract::domain::language_capability::REPO_SCOPE_EVIDENCE_LINE.to_string());
    assert_eq!(finding.analysis_mode(), None);
    let rendered = render(&single_finding_output(finding));
    assert!(!rendered.contains("repo-mode findings"), "{rendered}");
    assert!(
        rendered.contains("No repair is started for this finding ("),
        "{rendered}"
    );
}

/// #5531: a repo-scoped no-path Python finding keeps its test-gap reason;
/// scope text only replaces the placement/discriminator reasons.
#[test]
fn repo_scoped_python_no_static_path_keeps_test_gap_reason() {
    let mut finding = unknown_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.language = Some(LanguageId::Python);
    finding.language_status = Some(LanguageStatus::Preview);
    finding.probe.location = SourceLocation::new("pricing/__init__.py", 11, 1);
    finding.mark_repo_scoped();
    let rendered = render(&single_finding_output(finding));
    assert!(
        rendered.contains("ripr found no Python test that reaches this code"),
        "{rendered}"
    );
    assert!(!rendered.contains("repo-mode findings have no repair routing"));
}

/// #5531: repo-scoped TypeScript/JavaScript findings name the scope; the
/// diff control, and a contradictory legacy-line-only finding (no typed
/// repo scope, which fails closed), do not.
#[test]
fn repo_scoped_typescript_closed_packet_names_scope() {
    for (language, cell) in [
        (LanguageId::TypeScript, "typescript"),
        (LanguageId::JavaScript, "javascript"),
    ] {
        let scope_reason = format!(
            "repo-mode findings have no repair routing ({cell}/any/repo/repair_routing is not_proven)"
        );
        let mut diff = typescript_preview_finding(true);
        diff.language = Some(language);
        let diff_text = render(&single_finding_output(diff.clone()));
        assert!(!diff_text.contains("repo-mode findings"), "{diff_text}");

        let mut repo = diff.clone();
        repo.mark_repo_scoped();
        // The specific per-finding reason is kept after the scope reason.
        let specific = "TypeScript preview lacks a complete repair packet contract";
        let why = crate::output::preview_actionability::preview_actionability_for(&repo)
            .map(|a| a.why_not_actionable);
        assert_eq!(why, Some(format!("{scope_reason}; {specific}")));
        let rendered = render(&single_finding_output(repo.clone()));
        assert!(
            rendered.contains(&format!(
                "No repair is started for this finding ({scope_reason}; "
            )),
            "{rendered}"
        );
        // The `limitation:` row uses the same scope-qualified reason.
        // #15325: a JavaScript finding's human text names JavaScript; the
        // producer string (checked above) stays TypeScript-worded.
        let shown = if language == LanguageId::JavaScript {
            specific.replace("TypeScript", "JavaScript")
        } else {
            specific.to_string()
        };
        let card = render_finding(&repo);
        assert!(
            card.contains(&format!("limitation: {scope_reason}; {shown}")),
            "{card}"
        );
        assert!(!render_finding(&diff).contains("repo-mode findings"));

        let mut legacy = diff;
        legacy
            .evidence
            .push(ripr_contract::domain::language_capability::REPO_SCOPE_EVIDENCE_LINE.to_string());
        let why = crate::output::preview_actionability::preview_actionability_for(&legacy)
            .map(|a| a.why_not_actionable);
        assert!(
            !why.is_some_and(|w| w.contains("repo-mode findings")),
            "typed scope, not the evidence line, selects the reason"
        );
    }
}

/// #15325: a JavaScript finding is analyzed by the shared TypeScript
/// adapter, whose producer strings say "TypeScript preview". The human
/// block (digest and full) names the finding's own language; a TypeScript
/// finding keeps its label.
#[test]
fn javascript_finding_human_text_names_javascript_not_typescript() {
    for complete_packet in [false, true] {
        let mut js = typescript_preview_finding(complete_packet);
        js.language = Some(LanguageId::JavaScript);
        js.probe.location = SourceLocation::new("lib/price.js", 12, 1);
        let ts = typescript_preview_finding(complete_packet);

        let js_outputs = [
            render(&single_finding_output(js.clone())),
            render_full_with_config(&single_finding_output(js.clone()), &RiprConfig::default()),
            render_finding(&js),
        ];
        for rendered in js_outputs {
            if !complete_packet {
                assert!(rendered.contains("JavaScript preview"), "{rendered}");
            }
            // The shared-adapter note names both languages once; it is the
            // only permitted TypeScript mention for a JavaScript finding.
            let rest = rendered.replace("TypeScript/JavaScript", "");
            assert!(!rest.contains("TypeScript"), "{rendered}");
        }

        // Negative control: the same adapter text for a TypeScript finding
        // keeps the TypeScript label.
        let ts_rendered = render(&single_finding_output(ts.clone()));
        assert!(
            !ts_rendered
                .replace("TypeScript/JavaScript", "")
                .contains("JavaScript"),
            "{ts_rendered}"
        );
        let ts_block = render_finding(&ts);
        assert!(ts_block.contains("TypeScript"), "{ts_block}");
        assert!(
            !ts_block
                .replace("TypeScript/JavaScript", "")
                .contains("JavaScript"),
            "{ts_block}"
        );
        if !complete_packet {
            assert!(ts_rendered.contains("TypeScript preview"), "{ts_rendered}");
        }
    }
}

/// #15325: the JavaScript projection renames only adapter-phrase
/// `TypeScript` words, including one split from its phrase word by a wrap
/// break, and leaves shared-adapter names, other words and TypeScript
/// findings unchanged.
#[test]
fn javascript_projection_renames_only_adapter_phrases() {
    let mut js = typescript_preview_finding(false);
    js.language = Some(LanguageId::JavaScript);
    let block = "Next step \u{2014} TypeScript preview advisory: x\n\
            Missing check: Only heuristic TypeScript test links; see the TypeScript\n    preview card\n\
            limitation: changed TypeScript equality-boundary\n\
            note: TypeScript/JavaScript preview evidence only; runtime Bun/TypeScript execution\n\
            Related test: parses TypeScript files; TypeScriptFileFacts\n";
    let named = super::sections::name_finding_language(&js, block.to_string());
    assert_eq!(
        named,
        "Next step \u{2014} JavaScript preview advisory: x\n\
            Missing check: Only heuristic JavaScript test links; see the JavaScript\n    preview card\n\
            limitation: changed JavaScript equality-boundary\n\
            note: TypeScript/JavaScript preview evidence only; runtime Bun/TypeScript execution\n\
            Related test: parses TypeScript files; TypeScriptFileFacts\n"
    );
    assert_eq!(named.len(), block.len(), "wrap layout keeps its width");

    let ts = typescript_preview_finding(false);
    assert_eq!(
        super::sections::name_finding_language(&ts, block.to_string()),
        block
    );
}

/// #15325: the project's own text keeps its words. A JavaScript literal or
/// test name that reads like an adapter phrase is quoted as written, in
/// the full block and the digest, while the adapter's own prose is renamed.
#[test]
fn javascript_projection_keeps_project_text_that_reads_like_adapter_phrases() {
    let mut js = typescript_preview_finding(false);
    js.language = Some(LanguageId::JavaScript);
    js.probe.location = SourceLocation::new("lib/mode.js", 3, 1);
    js.probe.before = Some("return \"TypeScript preview disabled\";".to_string());
    js.probe.after = Some("return \"TypeScript preview enabled\";".to_string());
    js.probe.expression = "return \"TypeScript preview enabled\";".to_string();
    js.related_tests.push(RelatedTest {
        name: "accepts TypeScript test files".to_string(),
        file: PathBuf::from("test/mode.test.js"),
        line: 5,
        oracle_strength: OracleStrength::Weak,
        oracle_kind: OracleKind::ExactValue,
        oracle: Some("expect(mode()).toBe(\"TypeScript preview enabled\")".to_string()),
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    });
    for rendered in [
        render_finding(&js),
        render(&single_finding_output(js.clone())),
    ] {
        assert!(
            rendered.contains("\"TypeScript preview enabled\""),
            "{rendered}"
        );
        assert!(
            !rendered.contains("JavaScript preview enabled"),
            "{rendered}"
        );
        assert!(
            !rendered.contains("JavaScript preview disabled"),
            "{rendered}"
        );
        assert!(!rendered.contains("accepts JavaScript test"), "{rendered}");
        assert!(rendered.contains("JavaScript preview"), "{rendered}");
    }
    let block = "  Related test: test/a.js:1 accepts TypeScript test files\n\
            Next step \u{2014} TypeScript preview advisory: check `TypeScript preview` stays\n";
    assert_eq!(
        super::sections::name_finding_language(&js, block.to_string()),
        "  Related test: test/a.js:1 accepts TypeScript test files\n\
            Next step \u{2014} JavaScript preview advisory: check `TypeScript preview` stays\n"
    );
}

fn single_finding_output(finding: Finding) -> CheckOutput {
    CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 1,
            findings: 1,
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

// Build a TypeScript preview finding. With `complete_packet`, the evidence
// satisfies the shared repair-packet validator so
// `preview_actionability_for` reports `repair_packet_ready: true`.
fn typescript_preview_finding(complete_packet: bool) -> Finding {
    let mut finding = unknown_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.language = Some(LanguageId::TypeScript);
    finding.language_status = Some(LanguageStatus::Preview);
    finding.owner_kind = Some(crate::domain::OwnerKind::Function);
    finding.probe.location = SourceLocation::new("src/lib.ts", 2, 1);
    finding.evidence = vec![
        "owner: applyDiscount".to_string(),
        "gap_state: unknown".to_string(),
        "actionability_category: incomplete_repair_packet".to_string(),
        "why_not_actionable: TypeScript preview lacks a complete repair packet contract"
            .to_string(),
        "repair_route: project canonical TypeScript repair packet fields later".to_string(),
        "missing_actionability_fields: canonical_gap_id, verify_command".to_string(),
        "missing_graph_legs: verify_command, receipt_command".to_string(),
        "unlock_condition: project complete repair packet fields before public projection"
            .to_string(),
        "evidence_needed_to_promote: canonical gap identity and verify command".to_string(),
        "raw_evidence_ref: leg=rust_seam;file=src/lib.ts;line=2;kind=typescript_preview_probe;source_id=probe:src_lib.ts:2:typescript_preview;owner=applyDiscount;sample=if amount >= threshold".to_string(),
    ];
    if complete_packet {
        finding
            .evidence
            .push("typescript_verify_command: jest tests/discount.test.ts".to_string());
        finding
            .evidence
            .push("typescript_oracle_observed: result".to_string());
        finding
            .evidence
            .push("typescript_oracle_expected: 50".to_string());
        finding
            .activation
            .missing_discriminators
            .push(MissingDiscriminatorFact {
                value: "amount == threshold".to_string(),
                reason: "changed TypeScript equality-boundary lacks a concrete discriminator"
                    .to_string(),
                flow_sink: None,
                shape: DiscriminatorShape::Boundary,
                drafted_boundary: None,
            });
        finding.related_tests.push(RelatedTest {
            name: "applies discount at threshold".to_string(),
            file: PathBuf::from("tests/discount.test.ts"),
            line: 5,
            oracle_strength: OracleStrength::Weak,
            oracle_kind: OracleKind::ExactValue,
            oracle: Some("expect(result).toBe(50)".to_string()),
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        });
    }
    finding
}

#[test]
fn bounded_human_output_prefers_stable_gap_over_preview_with_route() {
    let mut stable = sample_finding();
    stable.id = "stable-gap".to_string();
    stable.probe.location = SourceLocation::new("src/stable.rs", 10, 1);

    let mut preview = sample_finding();
    preview.id = "preview-gap".to_string();
    preview.language = Some(LanguageId::TypeScript);
    preview.language_status = Some(LanguageStatus::Preview);
    preview.probe.location = SourceLocation::new("src/preview.ts", 1, 1);
    preview.recommended_next_step = Some("Add a TypeScript preview repair.".to_string());
    preview
        .evidence
        .push("suggested_verify_command: npm test -- pricing".to_string());

    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 2,
            findings: 2,
            weakly_exposed: 2,
            ..Summary::default()
        },
        findings: vec![preview, stable],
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

    let rendered = render(&output);

    assert!(rendered.contains("State: a test gap to inspect or repair"));
    assert!(rendered.contains("File: src/stable.rs:10"));
    assert!(!rendered.contains("File: src/preview.ts:1"));
    assert!(
        rendered.contains(
            "  1 lower-priority finding(s) omitted from default human output (TypeScript preview: 1).\n"
        ),
        "stable-over-preview ranking still omits the preview finding; Hidden must name it; got:\n{rendered}"
    );
}

#[test]
fn human_full_preserves_legacy_all_findings_output() {
    let mut first = sample_finding();
    first.id = "first".to_string();
    first.probe.location.line = 7;
    let mut second = sample_finding();
    second.id = "second".to_string();
    second.probe.location.line = 8;
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 2,
            findings: 2,
            weakly_exposed: 2,
            ..Summary::default()
        },
        findings: vec![first, second],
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

    let rendered = super::render_full_with_config(&output, &crate::config::RiprConfig::default());

    assert_eq!(rendered.matches("Changed\n").count(), 2);
    assert_eq!(rendered.matches("Change type\n").count(), 2);
    assert!(!rendered.contains("lower-priority finding(s) omitted"));
    assert!(!rendered.contains("Drill in:"));

    // #4379: the digest sends readers to human-full, so human-full must
    // carry every finding's drill-in pair, not lose them.
    let drill_in = crate::app::FindingDrillIn::Commands(crate::app::FindingNavigation::legacy());
    let navigated = super::render_full_with_config_and_navigation(
        &output,
        &crate::config::RiprConfig::default(),
        Some(&drill_in),
    );
    for id in ["first", "second"] {
        assert!(
            navigated.contains(&format!(
                "Drill in:\n  (finding id, for explain/context)\n  ripr explain {id}\n  ripr context --at {id}\n"
            )),
            "human-full must carry the labeled drill-in pair for {id}: {navigated}"
        );
    }
}

/// A root or ref with an apostrophe renders as bash `'\\''` escapes, which
/// PowerShell cannot parse; the plain-text follow-up carries the PowerShell
/// form, and an ordinary command prints no second line.
#[test]
fn context_follow_up_adds_powershell_form_only_when_it_differs() {
    let config = crate::config::RiprConfig::default();
    let finding = sample_finding();
    let apostrophe = super::render_finding_with_context_command(
        &finding,
        &config,
        "ripr context --root 'it'\\''s repo' --at probe:x",
        Path::new("."),
    );
    assert!(
        apostrophe.contains(
            "Next: ripr context --root 'it'\\''s repo' --at probe:x\n(PowerShell) ripr context --root 'it''s repo' --at probe:x\n"
        ),
        "{apostrophe}"
    );
    let typographic = super::render_finding_with_context_command(
        &finding,
        &config,
        "ripr context --root 'Steven’s repo' --at probe:x",
        Path::new("."),
    );
    assert!(
        typographic.contains("(PowerShell) ripr context --root 'Steven’’s repo' --at probe:x\n"),
        "{typographic}"
    );
    let plain = super::render_finding_with_context_command(
        &finding,
        &config,
        "ripr context --root 'café repo' --at probe:x",
        Path::new("."),
    );
    assert!(!plain.contains("(PowerShell)"), "{plain}");
    // U+201C inside a double-quoted span has no honest PowerShell form.
    // The same character inside `'...'` is SameAsBash and stays silent.
    let unavailable = super::render_finding_with_context_command(
        &finding,
        &config,
        "ripr context --root \"foo\u{201c}bar\" --at probe:x",
        Path::new("."),
    );
    assert!(
        unavailable.contains(&format!(
            "Next: ripr context --root \"foo\u{201c}bar\" --at probe:x\n(PowerShell) {}\n",
            crate::output::markdown::POWERSHELL_UNAVAILABLE_DISCLOSURE
        )),
        "{unavailable}"
    );
}

/// #4321: the exhaustive surface prints each finding's id once, so the
/// digest's `--format human-full` route ends at a nameable finding — the
/// same token `ripr explain`, `ripr context`, and the JSON `id` carry.
#[test]
fn human_full_prints_each_finding_id_exactly_once() {
    let mut first = sample_finding();
    first.id = "probe:src_lib.rs:predicate:c80557eb".to_string();
    first.probe.location.line = 7;
    let mut second = sample_finding();
    second.id = "probe:src_lib.rs:error_path:9af31c02".to_string();
    second.probe.location.line = 8;
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 2,
            findings: 2,
            weakly_exposed: 2,
            ..Summary::default()
        },
        findings: vec![first, second],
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

    let rendered = super::render_full_with_config(&output, &crate::config::RiprConfig::default());

    for id in [
        "probe:src_lib.rs:predicate:c80557eb",
        "probe:src_lib.rs:error_path:9af31c02",
    ] {
        assert_eq!(
            rendered.matches(&format!("  id: {id}\n")).count(),
            1,
            "each full-form finding block prints its id exactly once; got:\n{rendered}"
        );
    }
}

/// The drill-in commands for a `--worktree` check, built by the same
/// owner `ripr check` uses, so the renderer tests see the real argv.
/// The drill-in binds `--root` to the resolved repository (#3948), so the
/// rendered text carries the renderer directory. These tests pin the scope
/// flags, not the machine path: project the bound root back to `repo`.
fn unbound_repo_root(rendered: String) -> String {
    let bound =
        crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root("repo"));
    rendered.replace(&bound, "repo")
}

fn worktree_drill_in() -> crate::app::FindingDrillIn {
    let input = crate::app::CheckInput {
        root: PathBuf::from("repo"),
        base: Some("HEAD".to_string()),
        ..crate::app::CheckInput::default()
    };
    crate::app::FindingDrillIn::Commands(crate::app::finding_navigation_with_worktree(
        &input, None, false, true,
    ))
}

/// #4321: a `--worktree` run without `--write-artifact` still prints an
/// executable drill-in block: the commands carry `--worktree`, so they
/// replay the same uncommitted edits instead of committed history.
#[test]
fn worktree_digest_prints_worktree_drill_in_commands() {
    let finding = sample_finding();
    let finding_id = finding.id.clone();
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
            findings: 1,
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
    };

    let rendered = unbound_repo_root(super::render_bounded_with_config_and_navigation(
        &output,
        &crate::config::RiprConfig::default(),
        Some(&worktree_drill_in()),
        crate::app::CheckDiffProvenance::Worktree,
    ));

    assert!(
        rendered.contains(&format!(
            "Next: drill into the top finding:\n  (finding id, for explain/context)\n  ripr explain --root repo --base HEAD --worktree {finding_id}\n  ripr context --root repo --base HEAD --worktree --at {finding_id}\n"
        )),
        "the digest must print labeled worktree-scoped drill-in commands; got:\n{rendered}"
    );
    assert!(
        !rendered.contains("--write-artifact"),
        "an executable drill-in needs no artifact detour; got:\n{rendered}"
    );
}

/// #4321: the full form prints the same worktree-scoped commands under
/// every finding block, next to the finding's own `id:` line.
#[test]
fn worktree_human_full_prints_worktree_drill_in_per_finding() {
    let mut first = sample_finding();
    first.id = "first".to_string();
    first.probe.location.line = 7;
    let mut second = sample_finding();
    second.id = "second".to_string();
    second.probe.location.line = 8;
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 2,
            findings: 2,
            weakly_exposed: 2,
            ..Summary::default()
        },
        findings: vec![first, second],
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

    let rendered = unbound_repo_root(super::render_full_with_config_and_navigation(
        &output,
        &crate::config::RiprConfig::default(),
        Some(&worktree_drill_in()),
    ));

    for id in ["first", "second"] {
        assert!(
            rendered.contains(&format!("  id: {id}\n"))
                && rendered.contains(&format!(
                    "  (finding id, for explain/context)\n  ripr explain --root repo --base HEAD --worktree {id}\n"
                )),
            "each finding block must carry its id and labeled worktree drill-in; got:\n{rendered}"
        );
    }
    assert_eq!(
        rendered.matches("Drill in:").count(),
        2,
        "one drill-in block per finding; got:\n{rendered}"
    );
}

/// A `--worktree` full-form output whose findings are `suppressed`.
fn worktree_full_with_suppressed(suppressed: &[&str]) -> String {
    worktree_full_with_suppressed_and_drill_in(suppressed, &worktree_drill_in())
}

fn worktree_full_with_suppressed_and_drill_in(
    suppressed: &[&str],
    drill_in: &crate::app::FindingDrillIn,
) -> String {
    use crate::output::suppressions::{CheckSuppressionOutcome, SuppressedCheckFinding};
    let mut first = sample_finding();
    first.id = "first".to_string();
    first.probe.location.line = 7;
    let mut second = sample_finding();
    second.id = "second".to_string();
    second.probe.location.line = 8;
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 2,
            findings: 2,
            ..Summary::default()
        },
        findings: vec![first, second],
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: None,
        outside_root_changes: None,
        owner_opt_outs: Vec::new(),
        suppression: Some(CheckSuppressionOutcome {
            policy_path: "policy/ripr-suppressions.toml".to_string(),
            suppressed: suppressed
                .iter()
                .map(|id| SuppressedCheckFinding {
                    finding_id: (*id).to_string(),
                    selector: "src/**".to_string(),
                })
                .collect(),
            warnings: Vec::new(),
        }),
        analysis_outcome: None,
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    };
    unbound_repo_root(super::render_full_with_config_and_navigation(
        &output,
        &crate::config::RiprConfig::default(),
        Some(drill_in),
    ))
}

/// #4924 review: when policy suppresses every finding, no block prints,
/// so the per-finding commands never render. The full form still names
/// the same run's scoped listing and does not point at absent ids.
#[test]
fn worktree_full_lists_ids_when_every_finding_is_suppressed() {
    let rendered = worktree_full_with_suppressed(&["first", "second"]);
    assert!(
        rendered.contains(
            "Drill in: every finding in this run is suppressed by policy, so none printed above. List this run's finding ids with:\n  ripr check --root repo --base HEAD --worktree --json\n"
        ),
        "a fully suppressed worktree run must keep a scoped listing route; got:\n{rendered}"
    );
    assert!(
        !rendered.contains("  id: ") && !rendered.contains("ripr explain"),
        "no finding block or per-finding command prints under full suppression; got:\n{rendered}"
    );
}

/// A `--write-artifact` worktree run replays the artifact with `--from`,
/// which `ripr check` does not accept, so the all-suppressed listing
/// re-runs the original worktree scope instead.
#[test]
fn worktree_full_all_suppressed_listing_never_passes_from_to_check() {
    let input = crate::app::CheckInput {
        root: PathBuf::from("repo"),
        base: Some("HEAD".to_string()),
        ..crate::app::CheckInput::default()
    };
    let drill_in =
        crate::app::FindingDrillIn::Commands(crate::app::finding_navigation_with_worktree(
            &input,
            Some(std::path::Path::new("wt.json")),
            false,
            true,
        ));
    let rendered = worktree_full_with_suppressed_and_drill_in(&["first", "second"], &drill_in);
    assert!(
        rendered.contains("  ripr check --root repo --base HEAD --worktree --json\n"),
        "the listing must re-run the worktree scope; got:\n{rendered}"
    );
    assert!(
        !rendered.contains("ripr check --root repo --from"),
        "`ripr check` has no --from; got:\n{rendered}"
    );
}

/// The listing fallback is for full suppression only: one unsuppressed
/// finding keeps its own block and drill-in commands instead.
#[test]
fn worktree_full_partial_suppression_keeps_per_finding_drill_in() {
    let rendered = worktree_full_with_suppressed(&["first"]);
    assert!(
        rendered.contains("  id: second\n")
            && rendered.contains(
                "  (finding id, for explain/context)\n  ripr explain --root repo --base HEAD --worktree second\n",
            ),
        "the unsuppressed finding keeps its labeled drill-in; got:\n{rendered}"
    );
    assert_eq!(rendered.matches("Drill in:").count(), 1, "{rendered}");
    assert!(
        !rendered.contains("suppressed by policy, so none printed above"),
        "partial suppression must not print the all-suppressed fallback; got:\n{rendered}"
    );
}

#[test]
fn render_lists_policy_suppressed_findings_compactly_with_warnings() {
    use crate::output::suppressions::{CheckSuppressionOutcome, SuppressedCheckFinding};
    let finding = sample_finding();
    let finding_id = finding.id.clone();
    let location = finding.probe.location.file.display().to_string();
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
            findings: 1,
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
        suppression: Some(CheckSuppressionOutcome {
            policy_path: "policy/ripr-suppressions.toml".to_string(),
            suppressed: vec![SuppressedCheckFinding {
                finding_id,
                selector: "src/**".to_string(),
            }],
            warnings: vec![
                "exposure_gap suppression for `missing/**` did not match any current finding"
                    .to_string(),
            ],
        }),
        analysis_outcome: None,
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    };

    let rendered = render(&output);

    assert!(
        rendered.contains("Suppressed by policy (policy/ripr-suppressions.toml): 1 finding(s)")
    );
    assert!(rendered.contains("(selector: src/**)"));
    assert!(rendered.contains("policy warning: exposure_gap suppression for `missing/**`"));
    // The suppressed finding must not also render as a detailed block.
    assert!(!rendered.contains(&format!("WARNING {location}:7")));
}

#[test]
fn bounded_human_output_reports_no_actionable_gap_when_all_findings_suppressed() {
    use crate::output::suppressions::{CheckSuppressionOutcome, SuppressedCheckFinding};
    let finding = sample_finding();
    let finding_id = finding.id.clone();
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
            findings: 1,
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
        suppression: Some(CheckSuppressionOutcome {
            policy_path: "policy/ripr-suppressions.toml".to_string(),
            suppressed: vec![SuppressedCheckFinding {
                finding_id,
                selector: "src/**".to_string(),
            }],
            warnings: Vec::new(),
        }),
        analysis_outcome: None,
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    };

    let rendered = render(&output);

    assert!(rendered.contains("State: no gap selected for repair"));
    assert!(rendered.contains("all findings are suppressed by policy"));
    assert!(!rendered.contains("inspect the named static limitation"));
    assert!(!rendered.contains("Next: drill into the top finding:"));
}

#[test]
fn human_output_discloses_limited_partial_scope_run_state() -> Result<(), String> {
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
        analysis_outcome: None,
        partial_scope: Some(crate::analysis::PartialDiffScope {
            run_status: crate::analysis::PartialDiffScope::RUN_STATUS.to_string(),
            diff_identity: "sha256:abc".to_string(),
            file_budget: 2,
            line_budget: 100,
            budget_disclosures: vec!["clamped budget disclosure".to_string()],
            selected_files: vec!["src/a.rs".to_string()],
            unselected_files: vec!["src/b.rs".to_string()],
            selected_changed_lines: 60,
            uninspected_files_lower_bound: 3,
            uninspected_changed_lines_lower_bound: 180,
            stop_reason: crate::analysis::PartialDiffStopReason::FileBudget,
            next_file_changed_lines: Some(60),
            whole_diff_budgets: None,
            over_limit_files: Vec::new(),
            line_budget_limits: Vec::new(),
            partition_identity: "c".repeat(64),
        }),
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    };

    for rendered in [
        super::render_bounded_with_config(&output, &crate::config::RiprConfig::default()),
        super::render_full_with_config(&output, &crate::config::RiprConfig::default()),
    ] {
        for needle in [
            "run state limited_partial_scope",
            "stop reason: file_budget",
            "selected: src/a.rs",
            "NOT inspected: at least 3 changed file(s) and at least 180 changed line(s)",
            "not eligible as a gate, baseline, badge, or RIPR Zero input",
            "RIPR_PARTIAL_DIFF_FILE_BUDGET",
            "clamped budget disclosure",
            &format!("partition_identity: {}", "c".repeat(64)),
        ] {
            if !rendered.contains(needle) {
                return Err(format!(
                    "partial disclosure missing `{needle}` in:\n{rendered}"
                ));
            }
        }
    }

    // Full-scope runs carry no partial disclosure.
    let full = CheckOutput {
        analysis_outcome: None,
        partial_scope: None,
        ..output
    };
    assert!(
        !super::render_bounded_with_config(&full, &crate::config::RiprConfig::default())
            .contains("limited_partial_scope")
    );
    Ok(())
}

/// A partial-scope report whose scope record has the shape the real
/// selector produces for `stop_reason` (pinned against the selector by
/// `analysis::language::rust::tests::partial_stop_reason_shapes_match_the_human_disclosure_fixtures`).
fn partial_scope_output(
    stop_reason: crate::analysis::PartialDiffStopReason,
    uninspected_files: usize,
    uninspected_lines: usize,
) -> CheckOutput {
    use crate::analysis::PartialDiffStopReason;
    // file_budget 1 / line_budget 40: a file-budget stop selected one
    // 30-line file; a line-budget stop (file budget 7) selected 35 lines
    // and the next file would overshoot; a first-file stop selected one
    // 60-line file alone.
    let (file_budget, selected_changed_lines, next_file_changed_lines) = match stop_reason {
        PartialDiffStopReason::FileBudget => (1, 30, Some(30)),
        PartialDiffStopReason::LineBudget => (7, 35, Some(30)),
        PartialDiffStopReason::LineBudgetExceededOnFirstFile => (7, 60, None),
        PartialDiffStopReason::FileExceedsAnalysisLimit => (7, 35, None),
    };
    CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary::default(),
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
        partial_scope: Some(crate::analysis::PartialDiffScope {
            run_status: crate::analysis::PartialDiffScope::RUN_STATUS.to_string(),
            diff_identity: "sha256:abc".to_string(),
            file_budget,
            line_budget: 40,
            budget_disclosures: Vec::new(),
            selected_files: vec!["src/a.rs".to_string()],
            unselected_files: vec!["src/b.rs".to_string()],
            selected_changed_lines,
            uninspected_files_lower_bound: uninspected_files,
            uninspected_changed_lines_lower_bound: uninspected_lines,
            stop_reason,
            next_file_changed_lines,
            whole_diff_budgets: None,
            over_limit_files: Vec::new(),
            line_budget_limits: Vec::new(),
            partition_identity: "c".repeat(64),
        }),
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    }
}

#[test]
fn partial_scope_names_stopping_budget_size_finding_count_and_override() -> Result<(), String> {
    use crate::analysis::PartialDiffStopReason;
    let cases = [
        (
            PartialDiffStopReason::FileBudget,
            3,
            90,
            vec![
                "analysis stopped at the file budget of 1 changed file(s) \
                     (RIPR_PARTIAL_DIFF_FILE_BUDGET=1)",
                "Found 1 finding(s) before stopping.",
                "NOT inspected: at least 3 changed file(s) and at least 90 changed line(s); \
                     more findings may exist beyond the budget.",
                "raise RIPR_PARTIAL_DIFF_FILE_BUDGET to at least 2 and \
                     RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 60, then re-run.",
            ],
        ),
        (
            PartialDiffStopReason::LineBudget,
            2,
            30,
            vec![
                "analysis stopped at the line budget of 40 changed line(s) \
                     (RIPR_PARTIAL_DIFF_LINE_BUDGET=40)",
                "Found 1 finding(s) before stopping.",
                "more findings may exist beyond the budget.",
                "raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 65, then re-run.",
            ],
        ),
        (
            PartialDiffStopReason::LineBudgetExceededOnFirstFile,
            0,
            0,
            vec![
                "analysis stopped at the line budget of 40 changed line(s) \
                     (RIPR_PARTIAL_DIFF_LINE_BUDGET=40); the first selected file alone exceeded \
                     it and was analyzed whole",
                "Found 1 finding(s) before stopping.",
                "Every changed file ripr's language adapters read was selected",
                "this result stays partial and is not a complete-scope claim",
                "raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 60, then re-run.",
            ],
        ),
    ];
    for (stop_reason, files, lines, needles) in cases {
        let output = partial_scope_output(stop_reason, files, lines);
        for rendered in [
            super::render_bounded_with_config(&output, &crate::config::RiprConfig::default()),
            super::render_full_with_config(&output, &crate::config::RiprConfig::default()),
        ] {
            for needle in &needles {
                if !rendered.contains(needle) {
                    return Err(format!(
                        "{stop_reason:?}: partial disclosure missing `{needle}` in:\n{rendered}"
                    ));
                }
            }
            if rendered.contains("at least 0") {
                return Err(format!(
                    "{stop_reason:?}: `at least 0` printed as a count in:\n{rendered}"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn over_limit_stop_names_only_enabled_language_files_as_selected() -> Result<(), String> {
    // #13641 review: a fitting file whose adapter is disabled is never
    // selected, so the over-limit stop must not claim every fitting file
    // was selected — only every fitting file in an enabled language.
    use crate::analysis::PartialDiffStopReason;
    let mut output = partial_scope_output(PartialDiffStopReason::FileExceedsAnalysisLimit, 2, 2510);
    let scope = output
        .partial_scope
        .as_mut()
        .ok_or("fixture carries a partial scope")?;
    scope.over_limit_files = vec![crate::analysis::OverLimitFile {
        path: "src/b.rs".to_string(),
        changed_lines: 2500,
        limit: 2000,
        limit_env: "RIPR_MAX_DIFF_CHANGED_RUST_LINES",
    }];
    let rendered = super::render_full_with_config(&output, &crate::config::RiprConfig::default());
    let needle = "every enabled-language file that fits was selected and 1 file(s) \
                      that each exceed their language's limit on their own were left out";
    if !rendered.contains(needle) {
        return Err(format!("missing `{needle}` in:\n{rendered}"));
    }
    if rendered.contains("every file that fits was selected") {
        return Err(format!("unqualified selection claim in:\n{rendered}"));
    }
    Ok(())
}

#[test]
fn human_output_escapes_control_bytes_in_selected_paths() -> Result<(), String> {
    // A crafted diff filename with control bytes must not reach the
    // terminal verbatim (#2142 review): the display is escaped while the
    // raw path stays on the scope record.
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
        analysis_outcome: None,
        partial_scope: Some(crate::analysis::PartialDiffScope {
            run_status: crate::analysis::PartialDiffScope::RUN_STATUS.to_string(),
            diff_identity: "sha256:abc".to_string(),
            file_budget: 2,
            line_budget: 100,
            budget_disclosures: Vec::new(),
            selected_files: vec!["src/evil\u{1b}[2K.rs".to_string()],
            unselected_files: vec!["src/beyond.rs".to_string()],
            selected_changed_lines: 1,
            uninspected_files_lower_bound: 1,
            uninspected_changed_lines_lower_bound: 1,
            stop_reason: crate::analysis::PartialDiffStopReason::FileBudget,
            next_file_changed_lines: Some(60),
            whole_diff_budgets: None,
            over_limit_files: Vec::new(),
            line_budget_limits: Vec::new(),
            partition_identity: "c".repeat(64),
        }),
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    };

    let rendered =
        super::render_bounded_with_config(&output, &crate::config::RiprConfig::default());
    if rendered.contains('\u{1b}') {
        return Err("raw ESC byte reached the terminal display".to_string());
    }
    if !rendered.contains("selected: src/evil\\u{1b}[2K.rs") {
        return Err(format!("escaped path missing in:\n{rendered}"));
    }
    Ok(())
}

/// #9175: the human window lists the first five related tests, so a
/// retained demoted row in the second slot is shown, with its
/// disclosure, and the sixth row is not.
#[test]
fn render_finding_shows_a_retained_demoted_row_in_the_first_five_related_tests() {
    use crate::domain::{RelatedTestMiss, RelationReason};
    let mut finding = sample_finding();
    let template = finding.related_tests[0].clone();
    let row = |name: &str, reason: RelationReason| RelatedTest {
        name: name.to_string(),
        line: 10,
        relation_reason: Some(reason),
        relation_confidence: Some(reason.confidence()),
        miss: Some(RelatedTestMiss::NoCallPath),
        miss_support: None,
        ..template.clone()
    };
    finding.related_tests = vec![
        row("primary", RelationReason::DirectOwnerCall),
        row("retained_demoted", RelationReason::WeakTokenSubstring),
        row("doc_a", RelationReason::SameTestFile),
        row("doc_b", RelationReason::SameTestFile),
        row("doc_c", RelationReason::SameTestFile),
        row("doc_sixth", RelationReason::SameTestFile),
    ];
    let rendered = render_finding(&finding);
    let rows: Vec<&str> = rendered
        .lines()
        .filter(|line| line.trim_start().starts_with("- related test "))
        .collect();
    assert!(
        rows.iter().any(|row| row.contains("retained_demoted")),
        "{rows:#?}"
    );
    assert!(
        rows.iter().all(|row| !row.contains("doc_sixth")),
        "{rows:#?}"
    );
}

fn five_human_related_rows(finding: &Finding) -> Vec<String> {
    render_finding(finding)
        .lines()
        .filter(|line| line.trim_start().starts_with("- related test "))
        .map(str::to_string)
        .collect()
}

const RETAINED: &str = "truncate_to_zero_releases_shared_reference";

/// #9175 producer to consumer: a parser-backed finding with seven
/// location tests and three distinct-text assertions of a demoted
/// owner-calling test (total 10, window 8, one identity, primary
/// protected) renders exactly five related-test rows including it.
#[test]
fn render_finding_from_parser_backed_demoted_test_lists_it_in_the_five_rows() {
    let finding = crate::analysis::retention_fixture_finding(7, "truncated.truncate(0)", 3);
    assert_eq!(finding.related_tests_total(), 10);
    assert_eq!(finding.related_tests.len(), 8);
    assert_eq!(
        finding
            .related_tests
            .iter()
            .filter(|test| test.name == RETAINED)
            .count(),
        1
    );
    assert_ne!(finding.related_tests[0].name, RETAINED, "primary protected");
    let rows = five_human_related_rows(&finding);
    assert_eq!(rows.len(), 5, "{rows:#?}");
    let retained: Vec<_> = rows.iter().filter(|row| row.contains(RETAINED)).collect();
    assert_eq!(retained.len(), 1, "{rows:#?}");
    let demoted = finding
        .related_tests
        .iter()
        .find(|test| test.name == RETAINED);
    assert_eq!(
        demoted.map(|test| test.relation_reason),
        Some(Some(crate::domain::RelationReason::WeakTokenSubstring))
    );
    assert!(
        retained[0].contains("no established call path to the changed code; linked by name only"),
        "disclosure stays visible: {}",
        retained[0]
    );
}

#[test]
fn render_finding_from_parser_backed_controls_do_not_list_a_wrong_call() {
    let wrong = crate::analysis::retention_fixture_finding(9, "truncated.clear()", 1);
    assert!(
        five_human_related_rows(&wrong)
            .iter()
            .all(|row| !row.contains(RETAINED))
    );
    let no_overflow = crate::analysis::retention_fixture_finding(2, "truncated.truncate(0)", 1);
    assert!(no_overflow.related_tests.len() <= 8);
    assert!(
        no_overflow
            .related_tests
            .iter()
            .any(|test| test.name == RETAINED)
    );
}

#[test]
fn render_finding_includes_ripr_evidence_related_tests_gap_and_next_step() {
    let finding = sample_finding();
    let location = finding.probe.location.file.display().to_string();
    let related_path = finding.related_tests[0].file.display().to_string();

    let rendered = render_finding(&finding);

    assert!(rendered.contains(&format!("WARNING {location}:7")));
    assert!(rendered.contains("Changed\n"));
    assert!(rendered.contains("before: if enabled"));
    assert!(rendered.contains("after:  if disabled"));
    assert!(rendered.contains("Change type\n"));
    assert!(rendered.contains("family: predicate"));
    assert!(rendered.contains("Static exposure\n"));
    assert!(rendered.contains("weakly_exposed (warning, confidence 0.70)"));
    assert!(rendered.contains("Evidence\n"));
    assert!(rendered.contains("reach yes: reaches test"));
    assert!(rendered.contains("infection weak: weak mutation"));
    assert!(rendered.contains("propagation unknown: propagation unclear"));
    assert!(rendered.contains("observation yes: observed"));
    assert!(rendered.contains("discriminator no: no discriminator"));
    assert!(rendered.contains("local flow reaches returned value: disabled_result (line 8)"));
    assert!(rendered.contains(&format!(
        "{related_path}:22 test_handles_disabled uses strong exact value oracle: assert_eq!(actual, expected)"
    )));
    assert!(rendered.contains("source function argument value enabled = false at line 22"));
    assert!(rendered.contains("Weakness\n"));
    assert!(rendered.contains("missing strong oracle"));
    assert!(rendered.contains(
        "missing discriminator enabled == false: related tests do not use the changed value"
    ));
    assert!(rendered.contains("Next step\n"));
    assert!(rendered.contains("Add assertion for disabled path result"));
}

/// #9165: a related test whose oracle spans lines (a closure body, a
/// snapshot) is one evidence row, and a single-line oracle is unchanged.
#[test]
fn render_finding_keeps_a_multi_line_oracle_on_one_row() {
    let mut finding = sample_finding();
    finding.related_tests[0].oracle =
        Some("scope(|scope| {\n    scope.spawn(f);\n})\n.unwrap();".to_string());
    let related_path = finding.related_tests[0].file.display().to_string();

    let rendered = render_finding(&finding);

    assert!(
        rendered.contains(&format!(
            "{related_path}:22 test_handles_disabled uses strong exact value oracle: scope(|scope| {{ scope.spawn(f); }}) .unwrap();"
        )),
        "{rendered}"
    );
    assert!(!rendered.contains("scope.spawn(f);\n"), "{rendered}");

    // Negative control: the single-line oracle row is unchanged.
    let single = render_finding(&sample_finding());
    assert!(single.contains(&format!(
        "{related_path}:22 test_handles_disabled uses strong exact value oracle: assert_eq!(actual, expected)"
    )));
}

/// #9165: a multi-line observed value is one human row in both the
/// single-file (`at line N`) and mixed-file (`at path:N`) spellings.
#[test]
fn render_finding_keeps_a_multi_line_observed_value_on_one_row() {
    let fact = |line: usize, value: &str| ValueFact {
        line,
        text: "assert!(true);".to_string(),
        value: value.to_string(),
        context: ValueContext::AssertionArgument,
    };
    let render_with_files = |finding: &Finding, files: &[&str]| {
        let mut output = python_note_output(Summary::default(), None);
        output.findings = vec![finding.clone()];
        output.value_origins.record(
            finding,
            files
                .iter()
                .map(|file| Some(std::path::PathBuf::from(file)))
                .collect(),
        );
        super::render_full_with_config(&output, &RiprConfig::default())
    };
    let mut finding = sample_finding();
    finding.activation.observed_values = vec![fact(7, "a\nb")];
    let rendered = render_with_files(&finding, &["tests/pricing.rs"]);
    assert!(
        rendered.contains("source assertion argument value a b at line 7"),
        "{rendered}"
    );
    assert!(!rendered.contains("value a\nb"), "{rendered}");

    finding.activation.observed_values = vec![fact(7, "a\nb"), fact(9, "c")];
    let rendered = render_with_files(&finding, &["tests/pricing.rs", "tests/other.rs"]);
    assert!(
        rendered.contains("source assertion argument value a b at tests/pricing.rs:7"),
        "{rendered}"
    );
    assert!(!rendered.contains("value a\nb"), "{rendered}");
}

/// #8744: `unknown sink` is the one unglossed internal term in the
/// evidence window; the human render states its meaning beside the row
/// while the JSON evidence strings stay raw.
#[test]
fn render_finding_glosses_the_unknown_sink_row() {
    let mut finding = sample_finding();
    finding.flow_sinks = vec![FlowSinkFact {
        kind: FlowSinkKind::Unknown,
        text: "unknown sink".to_string(),
        line: 3,
        owner: None,
    }];

    let rendered = render_finding(&finding);

    assert!(
        rendered.contains(
            "local flow reaches unknown sink (line 3) — ripr could not classify \
                 where the changed value ends up; propagation confidence is limited"
        ),
        "{rendered}"
    );
}

/// #4320: the 5-related-test window must disclose the total — the number
/// of reaching tests is core exposure evidence, and an unmarked cap reads
/// as the whole evidence.
#[test]
fn evidence_window_discloses_related_tests_cap() {
    let mut finding = sample_finding();
    for index in 1..9 {
        finding.related_tests.push(RelatedTest {
            name: format!("test_extra_{index}"),
            file: PathBuf::from("tests/sample.rs"),
            line: 100 + index,
            oracle: None,
            oracle_kind: OracleKind::SmokeOnly,
            oracle_strength: OracleStrength::Weak,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        });
    }
    assert_eq!(finding.related_tests.len(), 9);

    let rendered = render_finding(&finding);

    assert_eq!(
        rendered.matches("related test tests/sample.rs:").count(),
        5,
        "only the windowed related tests render:\n{rendered}"
    );
    assert!(
        rendered.contains("related tests (showing 5 of 9; more in --format json)"),
        "expected the related-tests window disclosure; got:\n{rendered}"
    );
}

/// #4320: the 8-observed-value window must disclose the total — observed
/// values are the raw material for writing the missing-discriminator test,
/// and an unmarked cap can hide the one boundary value the reader needs.
#[test]
fn evidence_window_discloses_observed_values_cap() {
    let mut finding = sample_finding();
    // sample_finding already carries one observed value; 13 more make 14.
    for index in 0..13 {
        finding.activation.observed_values.push(ValueFact {
            line: 200 + index,
            text: format!("sample({index})"),
            value: format!("arg{index} = {index}"),
            context: ValueContext::FunctionArgument,
        });
    }
    assert_eq!(finding.activation.observed_values.len(), 14);

    let rendered = render_finding(&finding);

    assert_eq!(
        rendered.matches("source function argument value ").count(),
        8,
        "only the windowed observed values render:\n{rendered}"
    );
    assert!(
        rendered.contains(
            "source values (showing 8 of 14 read from related tests; full list in --format json)"
        ),
        "expected the observed-values window disclosure; got:\n{rendered}"
    );
}

fn restated_value_finding(observed: &str, fact_value: &str) -> Finding {
    let mut finding = sample_finding();
    finding.activation.observed_values = vec![ValueFact {
        line: 3,
        text: "pricing(50)".to_string(),
        value: fact_value.to_string(),
        context: ValueContext::FunctionArgument,
    }];
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "total == 100".to_string(),
        reason: format!(
            "No related test call places total equal to 100; observed total values: {observed}"
        ),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }];
    finding
}

fn explained(finding: &Finding) -> String {
    super::render_finding_with_context_command(
        finding,
        &crate::config::RiprConfig::default(),
        "ripr context --at probe:x",
        Path::new("."),
    )
}

/// #15421: explain skips the Evidence row its Weakness reason restates.
#[test]
fn explain_skips_source_value_row_the_discriminator_reason_restates() {
    let finding = restated_value_finding("50", "total = 50");
    let row = "source function argument value total = 50 at line 3";

    let rendered = explained(&finding);
    assert!(!rendered.contains(row), "{rendered}");
    assert!(rendered.contains("observed total values: 50"), "{rendered}");

    // human-full keeps the row.
    assert!(super::render_finding(&finding).contains(row));
}

/// #15594 review: skipping the only source-value row must not bring the
/// literal evidence lines back, which print only when no row was added.
#[test]
fn explain_skipping_the_only_value_row_keeps_literal_evidence_out() {
    let mut finding = restated_value_finding("50", "total = 50");
    // The value row is the only row beyond the five stage rows.
    finding.flow_sinks.clear();
    finding.related_tests.clear();
    let literal = "literal evidence line for the restated value";
    finding.evidence = vec![literal.to_string()];
    let full = super::render_finding(&finding);
    assert!(
        full.contains("source function argument value total = 50"),
        "{full}"
    );
    assert!(!full.contains(literal), "{full}");

    let rendered = explained(&finding);
    assert!(!rendered.contains(literal), "{rendered}");
    assert!(!rendered.contains("source function argument value total = 50"));
}

#[test]
fn explain_keeps_source_value_row_the_reason_does_not_restate() {
    let row = "source function argument value total = 50 at line 3";
    // A different value, a different name, and a value that only shares a
    // prefix with an observed one all keep the row.
    for observed in ["500", "5, 100"] {
        let rendered = explained(&restated_value_finding(observed, "total = 50"));
        assert!(rendered.contains(row), "{observed}:\n{rendered}");
    }
    let mut other_name = restated_value_finding("50", "amount = 50");
    other_name.activation.observed_values[0].value = "amount = 50".to_string();
    assert!(explained(&other_name).contains("source function argument value amount = 50"));
    // One of several observed values still restates the row.
    let several = restated_value_finding("7, 50, 90", "total = 50");
    assert!(!explained(&several).contains(row));
}

#[test]
fn explain_keeps_restated_row_when_the_window_is_truncated() {
    let mut finding = restated_value_finding("50", "total = 50");
    for index in 0..8 {
        finding.activation.observed_values.push(ValueFact {
            line: 200 + index,
            text: format!("sample({index})"),
            value: format!("arg{index} = {index}"),
            context: ValueContext::FunctionArgument,
        });
    }
    let rendered = explained(&finding);
    assert!(
        rendered
            .contains("source function argument values: total = 50 (line 3), arg0 = 0 (line 200),"),
        "{rendered}"
    );
    assert!(rendered.contains("showing 8 of 9"), "{rendered}");
}

/// #20589: `explain` prints one row per kind of source value; `human-full`
/// keeps one row per value.
#[test]
fn explain_groups_source_values_by_kind_and_full_keeps_one_row_each() {
    let mut finding = sample_finding();
    let fact = |line, value: &str, context| ValueFact {
        line,
        text: value.to_string(),
        value: value.to_string(),
        context,
    };
    finding.activation.observed_values = vec![
        fact(4, "7", ValueContext::AssertionArgument),
        fact(5, "limit = 9", ValueContext::FunctionArgument),
        fact(6, "8", ValueContext::AssertionArgument),
    ];

    let rendered = explained(&finding);
    assert!(
        rendered.contains(
            "  - source assertion argument values: 7 (line 4), 8 (line 6)\n  - source function argument value limit = 9 at line 5\n"
        ),
        "{rendered}"
    );
    let full = super::render_finding(&finding);
    for row in [
        "source assertion argument value 7 at line 4",
        "source function argument value limit = 9 at line 5",
        "source assertion argument value 8 at line 6",
    ] {
        assert!(full.contains(row), "{full}");
    }
}

/// #20589: a reason several tests share is written out once in `explain`, and
/// a different reason in between is never hidden behind the pointer.
#[test]
fn explain_states_a_reason_shared_by_consecutive_tests_once() {
    let mut finding = sample_finding();
    let mut row = finding.related_tests[0].clone();
    row.miss_support = None;
    finding.related_tests = [
        ("first", crate::domain::RelatedTestMiss::NoCallPath),
        ("second", crate::domain::RelatedTestMiss::NoCallPath),
        ("third", crate::domain::RelatedTestMiss::WeakAssertion),
        ("fourth", crate::domain::RelatedTestMiss::NoCallPath),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (name, miss))| {
        let mut row = row.clone();
        row.name = name.to_string();
        row.line = 10 + index;
        row.miss = Some(miss);
        row
    })
    .collect();
    let reason = "no established call path to the changed code";
    let line = |text: &str, name: &str| {
        text.lines()
            .find(|line| line.contains("related test ") && line.contains(&format!(" {name} ")))
            .map(str::to_string)
            .unwrap_or_default()
    };

    let rendered = explained(&finding);
    assert!(line(&rendered, "first").contains(reason), "{rendered}");
    assert!(
        line(&rendered, "second").ends_with("misses: same reason as above"),
        "{rendered}"
    );
    assert!(
        !line(&rendered, "third").contains("same reason")
            && line(&rendered, "third").contains("misses: "),
        "{rendered}"
    );
    assert!(line(&rendered, "fourth").contains(reason), "{rendered}");
    assert!(
        rendered.contains("  - 4 tests listed under Evidence above: misses\n"),
        "{rendered}"
    );

    let full = super::render_finding(&finding);
    assert!(line(&full, "second").contains(reason), "{full}");
    assert!(!full.contains("same reason as above"), "{full}");
}

/// #8389: a bare `at line N` is ambiguous once the shown window mixes
/// related-test files, so each line then names its file; a window from one
/// file keeps `at line N`.
#[test]
fn source_value_lines_name_the_test_file_only_when_files_differ() {
    let fact = |_file: &str, line: usize, value: &str, context| ValueFact {
        line,
        text: "assert!(true);".to_string(),
        value: value.to_string(),
        context,
    };
    let render_with_files = |finding: &Finding, files: &[&str]| {
        let mut output = python_note_output(Summary::default(), None);
        output.findings = vec![finding.clone()];
        output.value_origins.record(
            finding,
            files
                .iter()
                .map(|file| Some(std::path::PathBuf::from(file)))
                .collect(),
        );
        super::render_full_with_config(&output, &RiprConfig::default())
    };
    let mut finding = sample_finding();
    finding.activation.observed_values = vec![
        fact(
            "tests/pricing.rs",
            7,
            "true",
            ValueContext::AssertionArgument,
        ),
        fact("tests/other.rs", 9, "3", ValueContext::FunctionArgument),
    ];
    let rendered = render_with_files(&finding, &["tests/pricing.rs", "tests/other.rs"]);
    assert!(
        rendered.contains("source assertion argument value true at tests/pricing.rs:7"),
        "{rendered}"
    );
    assert!(
        rendered.contains("source function argument value 3 at tests/other.rs:9"),
        "{rendered}"
    );

    finding.activation.observed_values = vec![
        fact(
            "tests/pricing.rs",
            7,
            "true",
            ValueContext::AssertionArgument,
        ),
        fact("tests/pricing.rs", 9, "3", ValueContext::FunctionArgument),
    ];
    let rendered = render_with_files(&finding, &["tests/pricing.rs", "tests/pricing.rs"]);
    assert!(
        rendered.contains("source assertion argument value true at line 7"),
        "{rendered}"
    );
    assert!(!rendered.contains("tests/pricing.rs:"), "{rendered}");
}

/// #4320 review: beyond JSON's own ranked 32-value cap, both formats are
/// windows — the human pointer must name JSON's cap instead of promising
/// a full list no surface carries.
#[test]
fn evidence_window_observed_values_pointer_names_json_cap_beyond_it() {
    let mut finding = sample_finding();
    // sample_finding already carries one observed value; 41 more make 42
    // (over the 8-value human window and the 32-value ranked JSON cap).
    for index in 0..41 {
        finding.activation.observed_values.push(ValueFact {
            line: 300 + index,
            text: format!("sample({index})"),
            value: format!("arg{index} = {index}"),
            context: ValueContext::AssertionArgument,
        });
    }
    assert_eq!(finding.activation.observed_values.len(), 42);

    let rendered = render_finding(&finding);

    assert!(
        rendered.contains("source values (showing 8 of 42 read from related tests; --format json keeps a ranked 32)"),
        "the pointer must disclose JSON's ranked cap; got:\n{rendered}"
    );
    assert!(
        !rendered.contains("full list in --format json"),
        "no surface carries the full list at this size:\n{rendered}"
    );
}

/// #7476: `ripr explain` prints the same evidence window as check, but it
/// does not accept `--format`. The explain footnote must name check's JSON
/// format instead of a flag that `ripr explain --format json` rejects.
/// Check's own renderer keeps the flag, because that command accepts it.
#[test]
fn explain_evidence_window_names_check_json_not_an_explain_flag() {
    let mut finding = sample_finding();
    for index in 1..9 {
        finding.related_tests.push(RelatedTest {
            name: format!("test_extra_{index}"),
            file: PathBuf::from("tests/sample.rs"),
            line: 100 + index,
            oracle: None,
            oracle_kind: OracleKind::SmokeOnly,
            oracle_strength: OracleStrength::Weak,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        });
    }
    for index in 0..13 {
        finding.activation.observed_values.push(ValueFact {
            line: 200 + index,
            text: format!("sample({index})"),
            value: format!("arg{index} = {index}"),
            context: ValueContext::FunctionArgument,
        });
    }

    let explained = super::render_finding_with_context_command(
        &finding,
        &crate::config::RiprConfig::default(),
        "ripr context --at probe:x",
        Path::new("."),
    );
    assert!(
        explained.contains(
            "source values (showing 8 of 14 read from related tests; full list via ripr check, using its JSON format)"
        ),
        "{explained}"
    );
    assert!(
        explained.contains("related tests (showing 5 of 9; the rest are under Why this verdict)"),
        "{explained}"
    );
    assert!(
        !explained.contains("--format json"),
        "explain must not print a format flag it rejects:\n{explained}"
    );

    let checked = super::render_finding(&finding);
    assert!(
        checked.contains(
            "source values (showing 8 of 14 read from related tests; full list in --format json)"
        ),
        "{checked}"
    );
    assert!(
        checked.contains("related tests (showing 5 of 9; more in --format json)"),
        "{checked}"
    );

    // #18348: when ripr kept fewer rows than it matched, Why this verdict
    // lists only the kept ones, so the pointer says so without a row count.
    let mut capped = finding.clone();
    capped.related_tests_matched_total = Some(14);
    let capped_explained = super::render_finding_with_context_command(
        &capped,
        &crate::config::RiprConfig::default(),
        "ripr context --at probe:x",
        Path::new("."),
    );
    assert!(
        capped_explained.contains(
            "related tests (showing 5 of 14; the rest ripr kept are under Why this verdict)"
        ),
        "{capped_explained}"
    );

    for index in 0..28 {
        finding.activation.observed_values.push(ValueFact {
            line: 400 + index,
            text: format!("extra({index})"),
            value: format!("extra{index} = {index}"),
            context: ValueContext::AssertionArgument,
        });
    }
    let over_cap = super::render_finding_with_context_command(
        &finding,
        &crate::config::RiprConfig::default(),
        "ripr context --at probe:x",
        Path::new("."),
    );
    assert!(
        over_cap.contains(
            "source values (showing 8 of 42 read from related tests; ripr check, using its JSON format, keeps a ranked 32)"
        ),
        "{over_cap}"
    );
    assert!(!over_cap.contains("--format"), "{over_cap}");
}

/// #7476 review: the explain pointer rewrite used to run over the whole
/// rendered finding, so quoted source or a judged assertion that itself
/// contained a pointer phrase was silently changed and explain no longer
/// showed the analyzed code. The wording is now selected while the
/// evidence lines are built, so explain preserves those bytes verbatim
/// and only the window pointers carry the check-prose form.
#[test]
fn explain_preserves_source_and_oracle_containing_pointer_phrases() {
    let mut finding = sample_finding();
    finding.probe.before = Some("assert_eq!(list(), \"full list in --format json\")".to_string());
    finding.probe.after =
        Some("assert_eq!(list(), \"--format json keeps a ranked 32\")".to_string());
    if let Some(test) = finding.related_tests.first_mut() {
        test.oracle = Some("assert_eq!(line, \"; more in --format json\")".to_string());
    }
    for index in 0..13 {
        finding.activation.observed_values.push(ValueFact {
            line: 200 + index,
            text: format!("sample({index})"),
            value: format!("arg{index} = {index}"),
            context: ValueContext::FunctionArgument,
        });
    }

    let explained = super::render_finding_with_context_command(
        &finding,
        &crate::config::RiprConfig::default(),
        "ripr context --at probe:x",
        Path::new("."),
    );
    assert!(
        explained.contains("before: assert_eq!(list(), \"full list in --format json\")"),
        "explain changed the quoted source:\n{explained}"
    );
    assert!(
        explained.contains("after:  assert_eq!(list(), \"--format json keeps a ranked 32\")"),
        "explain changed the quoted source:\n{explained}"
    );
    assert!(
        explained.contains("assert_eq!(line, \"; more in --format json\")"),
        "explain changed the judged assertion:\n{explained}"
    );
    // Only the window pointer carries the explain wording.
    assert!(
        explained.contains(
            "source values (showing 8 of 14 read from related tests; full list via ripr check, using its JSON format)"
        ),
        "{explained}"
    );

    // Check's own renderer keeps both the flag pointer and the verbatim
    // source, pinning the distinction between the two surfaces.
    let checked = super::render_finding(&finding);
    assert!(
        checked.contains("before: assert_eq!(list(), \"full list in --format json\")"),
        "{checked}"
    );
    assert!(
        checked.contains(
            "source values (showing 8 of 14 read from related tests; full list in --format json)"
        ),
        "{checked}"
    );
}

/// #4320: the digest shows only the first related test; the line must
/// carry the total so the reader knows how much reaching-test evidence
/// exists. A single related test keeps the unmarked form.
#[test]
fn digest_related_test_line_carries_the_total() {
    let mut finding = sample_finding();
    finding.related_tests.push(RelatedTest {
        name: "test_second_observer".to_string(),
        file: PathBuf::from("tests/other.rs"),
        line: 9,
        oracle: None,
        oracle_kind: OracleKind::SmokeOnly,
        oracle_strength: OracleStrength::Weak,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    });

    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );

    assert!(
        digest.contains(
            "  Related test (1 of 2 matched rows): tests/sample.rs:22 test_handles_disabled\n",
        ),
        "expected the digest related-test total; got:\n{digest}"
    );

    let single = sample_finding();
    let digest = super::sections::render_finding_digest_with_config(
        &single,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );
    assert!(
        digest.contains("  Related test: tests/sample.rs:22 test_handles_disabled\n"),
        "a single related test keeps the unmarked form; got:\n{digest}"
    );
    assert!(!digest.contains("Related test (1 of"), "{digest}");
}

/// #6807: `related_tests_total()` is matched related-test rows (one
/// assertion, plus examined-miss rows), not distinct tests. A packed
/// finding with 81 rows and 8 listed tests must not read as 81 tests.
#[test]
fn digest_related_test_line_names_matched_rows_not_tests() {
    let mut finding = sample_finding();
    finding.related_tests = (0..8)
        .map(|index| RelatedTest {
            name: format!("test_{index}"),
            file: PathBuf::from("tests/sample.rs"),
            line: 10 + index,
            oracle: Some("assert_eq!(actual, expected)".to_string()),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        })
        .collect();
    finding.related_tests_matched_total = Some(81);

    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );

    assert!(
        digest.contains("  Related test (1 of 81 matched rows): tests/sample.rs:10 test_0\n"),
        "the digest must name matched rows, not tests; got:\n{digest}"
    );
    assert!(
        !digest.contains("Related test (1 of 81):"),
        "bare '1 of 81' still reads as 81 tests; got:\n{digest}"
    );
}

/// #4320: the digest missing-discriminator line discloses its window into
/// the full Weakness set (acceptance wording: `Missing discriminator (1 of 3)`).
#[test]
fn digest_missing_discriminator_discloses_one_of_n_window() {
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.missing = vec![
        format!("{MISSING_DISCRIMINATOR_VALUE_PREFIX}amount >= threshold"),
        "no strong oracle observes the boundary".to_string(),
        "no related test constructs the boundary input".to_string(),
    ];
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "amount >= threshold".to_string(),
        reason: "no related test call uses an amount at the threshold".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];

    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );

    assert!(
        digest.contains("  Missing check (1 of 3): amount >= threshold\n"),
        "expected the 1-of-3 window disclosure; got:\n{digest}"
    );
}

/// #2752: the `Changed` block rendered `before`/`after`/`expr` at full source
/// width, so one long expression printed 400+ characters on a single line.
///
/// It is bounded by *wrapping*, not truncation, and review on the fix
/// established why: `--format json` serializes only `probe.expression`, so
/// truncating here would leave a long `before` in no ripr output at all.
#[test]
fn render_finding_wraps_long_changed_expressions_without_losing_them() {
    let long_expr = format!(
        "if {}true",
        "decisions.iter().filter(|d| d.decision == \"blocking\").count() == 0 && ".repeat(6)
    );
    assert!(
        long_expr.chars().count() > 180,
        "fixture must exceed the display budget to exercise wrapping, got {}",
        long_expr.chars().count()
    );
    let mut finding = sample_finding();
    finding.probe.before = Some(long_expr.clone());
    finding.probe.after = Some(long_expr.clone());

    let rendered = render_finding(&finding);

    // Every line stays inside the budget...
    for line in rendered.lines() {
        let width = line.chars().count();
        assert!(
            width <= 180,
            "rendered line exceeds the display budget at {width} chars: {line}"
        );
    }
    // ...and no character of the expression is lost. Reassembling the
    // `before` block by stripping the label/indent column must reproduce it
    // exactly.
    // `  before: ` and the continuation indent are both exactly 10 columns.
    const LABEL_WIDTH: usize = 10;
    let indent = " ".repeat(LABEL_WIDTH);
    let reassembled: String = rendered
        .lines()
        .skip_while(|line| !line.starts_with("  before: "))
        .take_while(|line| line.starts_with("  before: ") || line.starts_with(&indent))
        .map(|line| line.get(LABEL_WIDTH..).unwrap_or_default())
        .collect();
    assert_eq!(
        reassembled, long_expr,
        "the wrapped before-block must reproduce the complete expression"
    );
    assert!(
        !rendered.contains('…'),
        "the exhaustive surface must not elide the expression"
    );
}

/// A whitespace-only change is a real behavior change when it is inside a
/// string literal. Collapsing whitespace would render both sides
/// identically and hide exactly the delta the finding is about.
#[test]
fn render_finding_preserves_whitespace_that_distinguishes_before_and_after() {
    let mut finding = sample_finding();
    finding.probe.before = Some("assert_eq!(msg, \"a  b\")".to_string());
    finding.probe.after = Some("assert_eq!(msg, \"a b\")".to_string());

    let rendered = render_finding(&finding);

    assert!(rendered.contains("  before: assert_eq!(msg, \"a  b\")"));
    assert!(rendered.contains("  after:  assert_eq!(msg, \"a b\")"));
}

/// A match-arm probe keeps the parser's head as `after` while `before` can
/// be the whole old arm. The head alone reads as an arm that lost its body,
/// so the row says it is the head and where the new body is (#9244).
#[test]
fn render_finding_marks_a_match_arm_head_only_after_row() {
    let mut finding = sample_finding();
    finding.probe.family = crate::domain::ProbeFamily::MatchArm;
    finding.probe.before = Some("Tier::Pro => seats * 20 + 5,".to_string());
    finding.probe.after = Some("Tier::Pro =>".to_string());

    let rendered = render_finding(&finding);

    assert!(rendered.contains("  before: Tier::Pro => seats * 20 + 5,\n"));
    assert!(rendered.contains("  after:  Tier::Pro =>\n"));
    assert!(
        rendered.contains("(arm head only; open the arm at "),
        "a head-only after row must say so; got:\n{rendered}"
    );
    assert!(rendered.contains(":7 to read its new body)"));
}

/// An arrow inside a literal or comment is not the head's arrow.
#[test]
fn render_finding_arm_note_ignores_arrows_in_literals_and_comments() {
    for (before, after) in [
        ("\"a=>b\" => 10,", "\"a=>b\" =>"),
        ("0 /* => */ => 10,", "0 /* => */ =>"),
    ] {
        let mut finding = sample_finding();
        finding.probe.family = crate::domain::ProbeFamily::MatchArm;
        finding.probe.before = Some(before.to_string());
        finding.probe.after = Some(after.to_string());
        assert!(
            render_finding(&finding).contains("(arm head only; open the arm at "),
            "{after}"
        );
    }
    let mut nested = sample_finding();
    nested.probe.family = crate::domain::ProbeFamily::MatchArm;
    nested.probe.before = Some("a => b => 1,".to_string());
    nested.probe.after = Some("a => b => 2,".to_string());
    assert!(!render_finding(&nested).contains("arm head only"));
}

/// Masking may hide a whole literal body, including its delimiters. A
/// final arm need not have a trailing comma to establish that body.
#[test]
fn render_finding_arm_note_preserves_literal_body_presence() {
    for body in [
        "\"old\"",
        "\"\"",
        "'a'",
        "'é'",
        r"'\n'",
        "r#\"old\"#",
        "b'a'",
        "/* \"not code\" */ \"body\"",
    ] {
        let mut finding = sample_finding();
        finding.probe.family = crate::domain::ProbeFamily::MatchArm;
        finding.probe.before = Some(format!("false => {body}"));
        finding.probe.after = Some("false =>".to_string());
        assert!(render_finding(&finding).contains("arm head only"), "{body}");

        finding.probe.before = Some("false => 10,".to_string());
        finding.probe.after = Some(format!("false => {body}"));
        assert!(
            !render_finding(&finding).contains("arm head only"),
            "{body}"
        );
    }
    for suffix in [
        "",
        "/* old body unread */",
        "// \"not a body\"",
        "/* 'x' */",
    ] {
        let mut finding = sample_finding();
        finding.probe.family = crate::domain::ProbeFamily::MatchArm;
        finding.probe.before = Some(format!("false => {suffix}"));
        finding.probe.after = Some("false =>".to_string());
        assert!(
            !render_finding(&finding).contains("arm head only"),
            "{suffix}"
        );
    }
}

/// Discriminating negatives: a pattern-only edit (old arm is also just a
/// head), a complete after arm, and a non-arm family add no note.
#[test]
fn render_finding_adds_no_arm_note_when_the_after_row_is_complete() {
    let mut head_edit = sample_finding();
    head_edit.probe.family = crate::domain::ProbeFamily::MatchArm;
    head_edit.probe.before = Some("1..=8 =>".to_string());
    head_edit.probe.after = Some("1..=9 =>".to_string());
    assert!(!render_finding(&head_edit).contains("arm head only"));

    // The producer joins the old body into `before` for a multiline head, so
    // a pattern-only edit arrives as a changed head over a bodied before.
    let mut multiline_head_edit = sample_finding();
    multiline_head_edit.probe.family = crate::domain::ProbeFamily::MatchArm;
    multiline_head_edit.probe.before = Some("0..=3 => 10,".to_string());
    multiline_head_edit.probe.after = Some("0..=4 =>".to_string());
    assert!(!render_finding(&multiline_head_edit).contains("arm head only"));

    let mut whole = sample_finding();
    whole.probe.family = crate::domain::ProbeFamily::MatchArm;
    whole.probe.before = Some("Tier::Pro => seats * 20,".to_string());
    whole.probe.after = Some("Tier::Pro => seats * 25,".to_string());
    assert!(!render_finding(&whole).contains("arm head only"));

    let mut other_family = sample_finding();
    other_family.probe.before = Some("x => y,".to_string());
    other_family.probe.after = Some("x =>".to_string());
    assert!(!render_finding(&other_family).contains("arm head only"));
}

/// #15420: a predicate whose block body changed too keeps the whole old
/// line as `before` while `after` is the new condition, so the row says
/// the after side is the condition and where the new line is.
#[test]
fn render_finding_marks_a_condition_only_after_row_over_a_whole_old_line() {
    let mut finding = sample_finding();
    finding.probe.family = crate::domain::ProbeFamily::Predicate;
    finding.probe.before = Some("if total >= 100 { total - 10 } else { total }".to_string());
    finding.probe.after = Some("total > 200".to_string());
    finding.probe.before_condition = Some("total >= 100".to_string());

    let rendered = render_finding(&finding);

    assert!(rendered.contains(
        "  before: if total >= 100 { total - 10 } else { total }\n          old condition: total >= 100\n  after:  total > 200\n"
    ));
    assert!(
        rendered.contains("(condition only; before is the whole old line; open "),
        "a condition-only after row over a whole old line must say so; got:\n{rendered}"
    );
    assert!(rendered.contains(":7 to read the new line)"));
}

/// Discriminating negatives: a cut old condition, a whole new line, a
/// brace inside a literal, and a non-predicate family add no note.
#[test]
fn render_finding_adds_no_condition_note_when_the_sides_match() {
    let note = "condition only;";
    let predicate = |before: &str, after: &str| {
        let mut finding = sample_finding();
        finding.probe.family = crate::domain::ProbeFamily::Predicate;
        finding.probe.before = Some(before.to_string());
        finding.probe.after = Some(after.to_string());
        render_finding(&finding)
    };
    assert!(!predicate("total >= 100", "total > 200").contains(note));
    assert!(!predicate("if a { b }", "if a { c }").contains(note));
    assert!(!predicate("s == \"{}\"", "s == \"x\"").contains(note));
    assert!(!predicate("if a { b }", "if a { b }").contains(note));
    // A closure body or struct literal inside a cut condition is not a
    // whole line's block (#15584 review).
    assert!(!predicate("v.iter().any(|x| { *x > 1 })", "v.iter().any(|x| *x > 2)").contains(note));
    assert!(!predicate("f(S { a: 1 })", "f(S::new(2))").contains(note));
    // `while` and `else if` heads over a whole old line get the note.
    // (Test text keeps braces balanced: the miss-closure scan in
    // related_test_role_tests skips this module by counting braces.)
    assert!(predicate("while n >= 1 { n -= 1 }", "n > 2").contains(note));
    assert!(predicate("else if n >= 1 { a }", "n > 2").contains(note));

    let mut arm = sample_finding();
    arm.probe.family = crate::domain::ProbeFamily::MatchArm;
    arm.probe.before = Some("x if a > 1 => { 2 }".to_string());
    arm.probe.after = Some("x if a > 2 =>".to_string());
    assert!(!render_finding(&arm).contains(note));

    // The old condition row (#15420) prints the condition the producer
    // carried, and only over a whole old line: a line with none carried
    // keeps the note without a row, and a carried value beside a cut
    // `before` is not printed.
    let row = "old condition:";
    let carried = |before: &str, after: &str, condition: &str| {
        let mut finding = sample_finding();
        finding.probe.family = crate::domain::ProbeFamily::Predicate;
        finding.probe.before = Some(before.to_string());
        finding.probe.after = Some(after.to_string());
        finding.probe.before_condition = Some(condition.to_string());
        render_finding(&finding)
    };
    assert!(
        carried("while n >= 1 { n -= 1 }", "n > 2", "n >= 1").contains("old condition: n >= 1\n")
    );
    let uncarried = predicate("while n >= 1 { n -= 1 }", "n > 2");
    assert!(uncarried.contains(note) && !uncarried.contains(row));
    assert!(!carried("total >= 100", "total > 200", "total >= 100").contains(row));
    let two_heads = predicate("if a > 1 { 1 } else if b > 2 { 2 }", "b > 3");
    assert!(two_heads.contains(note) && !two_heads.contains(row));
    let pattern = predicate("if let Shape { side } = shape { side }", "side > 3");
    assert!(pattern.contains(note) && !pattern.contains(row));
}

/// The `expr:` fallback is the same rendered fragment reached through a
/// different branch, so it gets the same treatment: wrapped, complete, and
/// not whitespace-normalized.
#[test]
fn render_finding_wraps_the_expr_fallback() {
    let mut finding = sample_finding();
    finding.probe.before = None;
    finding.probe.after = None;
    finding.probe.expression = format!("enabled && {}", "other.flag() && ".repeat(20));

    let rendered = render_finding(&finding);

    assert!(rendered.contains("  expr:   enabled && other.flag()"));
    for line in rendered.lines() {
        assert!(line.chars().count() <= 180, "line too wide: {line}");
    }
    let expr_lines = rendered
        .lines()
        .filter(|line| line.starts_with("  expr:   ") || line.starts_with("           "))
        .count();
    assert!(
        expr_lines > 1,
        "a long expression should wrap across continuation lines"
    );
}

/// A multi-line struct literal whose total length passes the budget while
/// every source line stays short must render line for line. Chunking the
/// whole value cut `BuildMetadata::EMPTY` into `EM` / `PTY,` on a real
/// `return_value` probe.
#[test]
fn render_finding_keeps_short_source_lines_of_a_long_multiline_fragment_whole() {
    let field = "            build: BuildMetadata::EMPTY,";
    let after = format!("Version {{\n{}\n        }}", [field; 6].join("\n"));
    assert!(
        after.chars().count() > 180,
        "fixture must exceed the display budget in total, got {}",
        after.chars().count()
    );
    let mut finding = sample_finding();
    finding.probe.before = None;
    finding.probe.after = Some(after.clone());

    let rendered = render_finding(&finding);

    let block: Vec<&str> = rendered
        .lines()
        .skip_while(|line| !line.starts_with("  after:  "))
        .take(8)
        .collect();
    assert_eq!(block.first().copied(), Some("  after:  Version {"));
    assert_eq!(
        block.iter().filter(|line| **line == field).count(),
        6,
        "each short source line must survive intact; got:\n{rendered}"
    );
    assert_eq!(block.last().copied(), Some("        }"));
}

#[test]
fn render_finding_uses_expr_and_fallback_evidence_when_no_before_after() {
    let mut finding = sample_finding();
    finding.probe.before = None;
    finding.probe.after = None;
    finding.flow_sinks.clear();
    finding.related_tests.clear();
    finding.activation.observed_values.clear();
    finding.evidence = vec!["fallback evidence line".to_string()];

    let rendered = render_finding(&finding);

    assert!(rendered.contains("expr:   enabled"));
    assert!(rendered.contains("  - fallback evidence line"));
}

#[test]
fn render_finding_deduplicates_missing_discriminator_value_line() {
    let mut finding = sample_finding();
    finding.missing = vec![
        "Missing check value: enabled == false".to_string(),
        "another gap".to_string(),
    ];

    let rendered = render_finding(&finding);

    assert_eq!(
        rendered
            .matches("missing discriminator enabled == false")
            .count(),
        1
    );
    assert!(rendered.contains("  - another gap"));
}

#[test]
fn render_finding_includes_language_metadata_when_present() {
    let mut finding = sample_finding();
    finding.language = Some(LanguageId::TypeScript);
    finding.language_status = Some(LanguageStatus::Preview);

    let rendered = render_finding(&finding);

    assert!(rendered.contains("Language\n"));
    assert!(rendered.contains("  language: typescript\n"));
    assert!(rendered.contains("  status: preview\n"));
}

#[test]
fn render_finding_includes_preview_actionability_without_raw_string_spam() {
    let mut finding = unknown_finding();
    finding.language = Some(LanguageId::TypeScript);
    finding.language_status = Some(LanguageStatus::Preview);
    finding.owner_kind = Some(crate::domain::OwnerKind::Function);
    finding.evidence = vec![
        "owner: discountedTotal".to_string(),
        "gap_state: unknown".to_string(),
        "actionability_category: incomplete_repair_packet".to_string(),
        "why_not_actionable: TypeScript preview lacks a complete repair packet contract"
            .to_string(),
        "repair_route: project canonical TypeScript repair packet fields later".to_string(),
        "missing_actionability_fields: canonical_gap_id, verify_command".to_string(),
        "evidence_needed_to_promote: canonical gap identity and verify command".to_string(),
        "raw_evidence_ref: file=src/lib.ts;line=2;kind=typescript_preview_probe;source_id=probe:src_lib.ts:2:typescript_preview;owner=discountedTotal".to_string(),
    ];
    finding.missing = vec![
        "TypeScript preview actionability `unknown` / `incomplete_repair_packet`: duplicate summary".to_string(),
    ];

    let rendered = render_finding(&finding);

    assert!(rendered.contains("Preview actionability\n"));
    assert!(rendered.contains("  authority: preview_advisory_only\n"));
    assert!(rendered.contains("  gap state: unknown\n"));
    assert!(rendered.contains("  category: incomplete_repair_packet\n"));
    assert!(rendered.contains("  repair packet ready: false\n"));
    assert!(rendered.contains("  raw evidence: src/lib.ts:2 (typescript_preview_probe)"));
    assert!(rendered.contains("  - owner: discountedTotal\n"));
    assert!(!rendered.contains("  - gap_state: unknown\n"));
    assert!(!rendered.contains("duplicate summary"));
}

#[test]
fn render_finding_includes_bun_cross_language_grip() {
    let mut finding = unknown_finding();
    finding.language = Some(LanguageId::TypeScript);
    finding.language_status = Some(LanguageStatus::Preview);
    finding.owner_kind = Some(crate::domain::OwnerKind::Function);
    finding.evidence = vec![
        "owner: Blob::from_js_without_defer_gc".to_string(),
        "gap_state: static_limitation".to_string(),
        "actionability_category: cross_language_oracle_visibility_unresolved".to_string(),
        "why_not_actionable: TypeScript cross-language preview is a named limitation until the external oracle path is visible".to_string(),
        "repair_route: analysis/cross-language-oracle-visibility".to_string(),
        "missing_graph_legs: boundary_discriminator:resizable_array_buffer".to_string(),
        "unlock_condition: add or inspect the missing external TypeScript discriminator(s) in test/js/web/fetch/blob.test.ts and keep repair-packet projection blocked until verify, receipt, and edit-surface evidence exists".to_string(),
        "evidence_needed_to_promote: bridge calibration and non-preview repair packet contract"
            .to_string(),
        "raw_evidence_ref: leg=rust_seam;file=src/jsc/Blob.rs;line=42;kind=rust_boundary;source_id=probe:src_jsc_Blob_rs:42:typescript_bun_ub_cross_language_preview;owner=Blob::from_js_without_defer_gc;sample=array_buffer.shared || array_buffer.resizable".to_string(),
        "typescript_bun_ub_bridge_hint: confidence=configured_hint rust_file=src/jsc/Blob.rs rust_owner=Blob::from_js_without_defer_gc rust_boundary=\"array_buffer.shared || array_buffer.resizable\" ts_test_file=test/js/web/fetch/blob.test.ts".to_string(),
        "typescript_bun_ub_bridge_verdict: ts_missing_resizable missing_discriminators=resizable_array_buffer action=route_cross_language_oracle_visibility_limitation suggested_test_file=test/js/web/fetch/blob.test.ts repair_packet_ready=false".to_string(),
        "typescript_bun_ub_cross_language_grip: state=rust_ungripped_ts_missing_discriminator rust_grip=ungripped ts_verdict=ts_missing_resizable action=route_cross_language_oracle_visibility_limitation authority=preview_advisory_only suggested_test_file=test/js/web/fetch/blob.test.ts repair_packet_ready=false".to_string(),
        "typescript_bun_ub_test_placement: rank=1 suggested_test_file=test/js/web/fetch/blob.test.ts reason=\"existing Blob + ArrayBuffer integration tests live there; missing discriminator is resizable ArrayBuffer\" basis=configured_bridge_suggested_test_file,same_js_surface,same_boundary_vocabulary authority=preview_advisory_only repair_packet_ready=false".to_string(),
        "typescript_bun_ub_bridge_hint: confidence=configured_hint rust_file=src/jsc/array_buffer.rs rust_owner=copy_to_unshared rust_boundary=\"array_buffer.shared || array_buffer.resizable\" ts_test_file=test/js/web/fetch/blob.test.ts".to_string(),
        "typescript_bun_ub_bridge_verdict: ts_missing_shared missing_discriminators=shared_array_buffer action=route_cross_language_oracle_visibility_limitation suggested_test_file=test/js/web/fetch/blob.test.ts repair_packet_ready=false".to_string(),
        "typescript_bun_ub_cross_language_grip: state=rust_ungripped_ts_missing_discriminator rust_grip=ungripped ts_verdict=ts_missing_shared action=route_cross_language_oracle_visibility_limitation authority=preview_advisory_only suggested_test_file=test/js/web/fetch/blob.test.ts repair_packet_ready=false".to_string(),
    ];

    let rendered = render_finding(&finding);

    assert!(rendered.contains("  Bun cross-language grip 1/2:\n"));
    assert!(rendered.contains("    state: rust_ungripped_ts_missing_discriminator\n"));
    assert!(rendered.contains("  Bun cross-language grip 2/2:\n"));
    assert!(rendered.contains("    Rust seam: src/jsc/array_buffer.rs owner=copy_to_unshared"));
    assert!(rendered.contains(
        "    Rust seam: src/jsc/Blob.rs owner=Blob::from_js_without_defer_gc boundary=array_buffer.shared || array_buffer.resizable\n"
    ));
    assert!(rendered.contains(
        "    TypeScript evidence: test/js/web/fetch/blob.test.ts verdict=ts_missing_resizable confidence=configured_hint\n"
    ));
    assert!(rendered.contains("    missing discriminators: resizable_array_buffer\n"));
    assert!(
        rendered
            .contains("    missing graph legs: boundary_discriminator:resizable_array_buffer\n")
    );
    assert!(rendered.contains(
        "    unlock condition: add or inspect the missing external TypeScript discriminator(s) in test/js/web/fetch/blob.test.ts and keep repair-packet projection blocked until verify, receipt, and edit-surface evidence exists\n"
    ));
    assert!(
        rendered.contains("    limitation category: cross_language_oracle_visibility_unresolved\n")
    );
    assert!(rendered.contains("    repair route: analysis/cross-language-oracle-visibility\n"));
    assert!(rendered.contains("    action: route_cross_language_oracle_visibility_limitation\n"));
    assert!(rendered.contains("    suggested test file: test/js/web/fetch/blob.test.ts\n"));
    assert!(rendered.contains("    placement: rank 1 test/js/web/fetch/blob.test.ts\n"));
    assert!(rendered.contains(
        "    placement reason: existing Blob + ArrayBuffer integration tests live there; missing discriminator is resizable ArrayBuffer\n"
    ));
    assert_eq!(
        rendered
            .matches("    placement: rank 1 test/js/web/fetch/blob.test.ts\n")
            .count(),
        1,
        "only the Blob profile may receive placement evidence"
    );
    let copy_profile = rendered
        .split("  Bun cross-language grip 2/2:\n")
        .nth(1)
        .unwrap_or_default();
    assert!(!copy_profile.is_empty(), "expected copy profile rendering");
    assert!(
        !copy_profile.contains("    placement:"),
        "copy_to_unshared must not receive placement evidence"
    );
    assert!(rendered.contains("    proof mode: observable_red_green\n"));
    assert!(rendered.contains(
        "    proof mode reason: The missing TypeScript discriminator belongs in an existing bridged stable-byte observer route; future proof should be a system-Bun red/patched-green witness after the discriminator is added.\n"
    ));
    assert!(rendered.contains(
        "    proof execution: runtime=false mutation=false miri=false proof_claim=false\n"
    ));
    assert!(rendered.contains("    advisory packet:\n"));
    assert!(rendered.contains("      version: bun_cross_language_advisory_packet.v1\n"));
    assert!(
        rendered.contains("      next action: add_typescript_discriminator_in_suggested_file\n")
    );
    assert!(rendered.contains("      ts test file: test/js/web/fetch/blob.test.ts\n"));
    assert!(rendered.contains(
        "      suggested shape: Add new ArrayBuffer(..., { maxByteLength: ... }) through Blob/view with a stable-byte byte/text/value assertion.\n"
    ));
    assert!(rendered.contains(
        "      stop condition: Stop if placement evidence disappears or the stable-byte assertion requires production-code, public API, or test-framework changes.\n"
    ));
    assert!(rendered.contains(
        "      must not change: Rust production behavior, public API, test framework shape, generated tests, runtime Bun/TypeScript execution, public repair-packet authority\n"
    ));
    assert!(rendered.contains("      public repair packet: false\n"));
    assert!(rendered.contains("      repair packet ready: false\n"));
    assert!(rendered.contains("    authority: preview_advisory_only\n"));
    assert!(rendered.contains("    repair packet ready: false\n"));
}

#[test]
fn render_finding_includes_perl_preview_card_as_advisory_human_surface() {
    let mut finding = unknown_finding();
    add_perl_preview_card_inputs(&mut finding);

    let rendered = render_finding(&finding);

    assert!(rendered.contains("Perl preview card (advisory)\n"));
    assert!(rendered.contains("  card version: perl_preview_card.v1\n"));
    assert!(rendered.contains("  authority: preview_advisory_only (perl/preview)\n"));
    assert!(
        rendered.contains("  surface scope: check_json_human_sarif_github_gap_ledger_markdown\n")
    );
    assert!(rendered.contains("  public projection ready: true\n"));
    assert!(rendered.contains("  public repair packet: false\n"));
    assert!(rendered.contains("  repair packet ready: false\n"));
    assert!(rendered.contains("  agent packet ready: false\n"));
    assert!(rendered.contains("  gate candidate: false\n"));
    assert!(rendered.contains("  badge candidate: false\n"));
    assert!(rendered.contains("  RIPR Zero candidate: false\n"));
    assert!(rendered.contains("  packet id: perl-preview:gap-return\n"));
    assert!(rendered.contains(
        "  canonical gap: gap:perl:lib/My/App.pm:My::App::discount:return_value:exact_return_assertion:return_value\n"
    ));
    assert!(rendered.contains("  changed owner: perl:lib/My/App.pm::My::App::discount\n"));
    assert!(rendered.contains("  repair route: add_exact_return_assertion\n"));
    assert!(rendered.contains("  missing discriminator: return_value\n"));
    assert!(rendered.contains("  target test shape: Test::More exact_return_assertion\n"));
    assert!(rendered.contains("  suggested location: t/app.t::discount_smoke\n"));
    assert!(
        rendered
            .contains("  suggested assertion: assert the exact returned `return_value` value\n")
    );
    assert!(rendered.contains("  verify: prove t/app.t (preview_fact_only_not_delegated)\n"));
    assert!(rendered.contains("  receipt: preview_available_not_delegated\n"));
    assert!(rendered.contains("  raw evidence: perl_change lib/My/App.pm:8 (perl_change)"));
    assert!(rendered.contains("  stop if:\n"));
    assert!(rendered.contains("    - perl-lsp packet status changes\n"));
    assert!(rendered.contains("  must not change:\n"));
    assert!(rendered.contains("    - do not edit Perl production code\n"));
    assert!(!rendered.contains("ripr agent receipt --root"));
    assert!(!rendered.contains("perl_allowed_edit_boundary"));
    assert!(!rendered.contains("perl_forbidden_edit_boundary"));
    assert!(!rendered.contains("allowed edit"));
    assert!(!rendered.contains("forbidden edit"));
    assert!(!rendered.contains("perl_internal_agent_packet"));
    assert!(!rendered.contains("perl_repair_card"));
}

#[test]
fn render_finding_omits_language_metadata_when_absent() {
    let rendered = render_finding(&sample_finding());

    assert!(!rendered.contains("Language\n"));
    assert!(!rendered.contains("language:"));
    assert!(!rendered.contains("status:"));
}

#[test]
fn render_finding_omits_rust_default_language_metadata() {
    let mut finding = sample_finding();
    finding.language = Some(LanguageId::Rust);
    finding.language_status = Some(LanguageStatus::Stable);

    let rendered = render_finding(&finding);

    assert!(!rendered.contains("Language\n"));
    assert!(!rendered.contains("language: rust"));
    assert!(!rendered.contains("status: stable"));
}

#[test]
fn render_finding_includes_probe_owner_when_present() {
    let mut finding = sample_finding();
    finding.probe.owner = Some(SymbolId("python:src/pricing.py::discount".to_string()));

    let rendered = render_finding(&finding);

    assert!(rendered.contains("  owner:  python:src/pricing.py::discount\n"));
}

#[test]
fn render_finding_includes_canonical_gap_when_present() {
    let mut finding = sample_finding();
    finding.canonical_gap = Some(FindingCanonicalGap {
        id: "gap:python:src/pricing.py:discount:predicate_boundary:predicate:amount>=threshold"
            .to_string(),
        language: "python".to_string(),
        file: "src/pricing.py".to_string(),
        owner: "discount".to_string(),
        behavior_kind: "predicate_boundary".to_string(),
        probe_kind: "predicate".to_string(),
        normalized_discriminator: "amount>=threshold".to_string(),
    });

    let rendered = render_finding(&finding);

    assert!(rendered.contains(
        "  gap id (for scripts): gap:python:src/pricing.py:discount:predicate_boundary:predicate:amount>=threshold\n"
    ));
}

#[test]
fn human_output_includes_effective_stop_reasons_for_unknowns() {
    let output = render_finding(&unknown_finding());

    assert!(output.contains("Stop reasons:"));
    assert!(output.contains("(static_probe_unknown)\n"));
}

/// #4323: a stop reason renders its gloss beside the token, the way the
/// `Static limitation` section already does, so the reader learns why.
#[test]
fn human_output_glosses_stop_reasons() {
    let output = render_finding(&unknown_finding());

    assert!(
        output.contains(
            "  - ripr could not model this change well enough to classify it (static_probe_unknown)\n"
        ),
        "{output}"
    );
}

fn uniqueness_unknown_finding() -> Finding {
    let mut finding = unknown_finding();
    finding.class = ExposureClass::StaticUnknown;
    finding.ripr.reach = StageEvidence::new(
        StageState::Unknown,
        Confidence::Low,
        "ripr cannot tell which `parse` a test calls because that name is not unique in the workspace",
    );
    finding.stop_reasons = vec![StopReason::HelperIdentityUnresolved];
    finding.missing = vec![
        "helper chain abstains: `parse` is not a unique function in the workspace".to_string(),
    ];
    finding
}

#[test]
fn uniqueness_unknown_human_names_identity_not_probe_shape() {
    let finding = uniqueness_unknown_finding();
    let output = render_finding(&finding);
    assert!(output.contains("reach unknown:"), "{output}");
    assert!(!output.contains("reach no:"), "{output}");
    assert!(!output.contains("No static test path"), "{output}");
    assert!(output.contains("helper_identity_unresolved"), "{output}");
    assert!(
        output.contains("which workspace function") && output.contains("not unique"),
        "{output}"
    );
    assert!(
        !output.contains("no probe shape") && !output.contains("probe shape"),
        "{output}"
    );

    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );
    assert!(digest.contains("Evidence: reach unknown"), "{digest}");
    assert!(!digest.contains("Evidence: reach no"), "{digest}");
}

/// #4323 review: guidance just under the budget must count the label, so
/// the rendered line never runs past 180 characters.
#[test]
fn digest_next_step_line_counts_its_label_against_the_budget() {
    let mut finding = sample_finding();
    let guidance = format!("{} remedy.", "word ".repeat(34));
    assert!(
        (170..=180).contains(&guidance.chars().count()),
        "{guidance}"
    );
    finding.recommended_next_step = Some(guidance);

    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );

    assert!(
        digest.lines().all(|line| line.chars().count() <= 180),
        "no digest line exceeds the budget; got:\n{digest}"
    );
    assert!(digest.contains("remedy"), "{digest}");
}

/// #4323: the default no-path guidance is ~330 characters and ends with
/// the remedy. The digest used to cut it at 180 characters, so the
/// imperative ("add a co-located test ...") never rendered.
#[test]
fn digest_next_step_keeps_the_remedy_clause() {
    let mut finding = sample_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.recommended_next_step = Some(crate::domain::NO_STATIC_PATH_NEXT_STEP.to_string());

    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );
    // The field is its first line plus the four-space continuation lines.
    let mut lines = digest
        .lines()
        .skip_while(|line| !line.starts_with("  Next step: "));
    let mut next_step = lines
        .next()
        .map(|line| line.trim_start_matches("  Next step: ").to_string())
        .unwrap_or_default();
    for line in lines.take_while(|line| line.starts_with("    ")) {
        next_step.push(' ');
        next_step.push_str(line.trim());
    }
    let flattened = next_step.split_whitespace().collect::<Vec<_>>().join(" ");

    assert!(
        flattened.ends_with(
            "add a co-located test that reaches and observes the changed behavior so an assertion can notice if it is wrong"
        ),
        "digest must keep the remedy; got:\n{digest}"
    );
    assert!(
        !next_step.contains('\u{2026}'),
        "digest must not truncate; got:\n{digest}"
    );
    assert!(
        digest.lines().all(|line| line.chars().count() <= 180),
        "wrapped lines stay within the display budget; got:\n{digest}"
    );
}

/// #4324: evidence ordering is pipeline-ordered, so a positional 2-line
/// window hid propagation/observation/discriminator behind a bare count.
/// The digest names all five stage states compactly — every stage always
/// has a line, so no stage is ever silently dropped — and keeps the
/// 2-line detail window with an honest remainder disclosure that names
/// the recovery format.
#[test]
fn digest_names_all_five_stage_states_and_keeps_the_remainder_disclosure() {
    let finding = sample_finding();

    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );

    assert!(
        digest.contains(
            "  Evidence: reach yes · infection weak · propagation unknown · observation yes · assertion no\n"
        ),
        "digest must name all five stage states; got:\n{digest}"
    );
    // sample_finding carries flow-sink, related-test and observed-value
    // lines beyond the five stage lines, so the window cannot show
    // everything and the remainder disclosure must fire.
    assert!(
        digest.contains("more detail line(s) in --format human-full"),
        "digest must keep an honest remainder disclosure; got:\n{digest}"
    );
    assert!(
        digest.lines().all(|line| line.chars().count() <= 180),
        "the compact stage line stays within the display budget; got:\n{digest}"
    );
}

/// #10481: after the first run the legend collapses to one pointer line;
/// every other digest line, including the Evidence stage line, is kept.
#[test]
fn bounded_evidence_legend_collapses_to_one_pointer_line() {
    let output = bounded_output_with_findings(vec![sample_finding()]);
    let full = super::render_bounded_with_config(&output, &RiprConfig::default());
    let mut config = RiprConfig::default();
    config.reports.human_legend = crate::config::HumanLegend::Pointer;
    let pointer = super::render_bounded_with_config(&output, &config);

    assert!(full.contains("    Stages (static evidence):"), "{full}");
    assert!(!pointer.contains("Stages (static evidence)"), "{pointer}");
    assert!(!pointer.contains("Summary terms:"), "{pointer}");
    assert_eq!(
        pointer.matches("    Terms: rerun with `--legend`").count(),
        1,
        "{pointer}"
    );
    let evidence = full
        .lines()
        .find(|line| line.starts_with("  Evidence: reach "))
        .map(str::to_string);
    assert!(evidence.is_some(), "{full}");
    assert!(
        pointer
            .lines()
            .any(|line| Some(line) == evidence.as_deref()),
        "{pointer}"
    );
    // Full prints the `Evidence terms:` header and the eleven legend lines
    // above `Start here:` (12 lines) and drops the pointer line, which would
    // tell the reader to rerun for the legend it already shows; pointer
    // keeps only the pointer line. Net: 12 - 1 = 11.
    assert_eq!(full.lines().count() - 11, pointer.lines().count());
    assert_eq!(full.matches("rerun with `--legend`").count(), 0, "{full}");
}

/// #9373 item 1: stage names and conservative state words are explained
/// beside the selected finding, once even when many findings are hidden.
#[test]
fn bounded_evidence_legend_explains_stages_and_states_once() {
    let findings = (0..3)
        .map(|index| {
            let mut finding = sample_finding();
            finding.id = format!("legend-finding-{index}");
            finding.probe.location.line += index;
            finding
        })
        .collect();
    let output = bounded_output_with_findings(findings);
    assert_eq!(
        output.findings.len(),
        3,
        "the legend needs real hidden subjects"
    );
    assert_eq!(
        output
            .findings
            .iter()
            .map(|finding| &finding.id)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        3,
        "finding identities must stay distinct before testing omission"
    );
    let rendered = render(&output);

    assert_eq!(rendered.matches("  Evidence: reach ").count(), 1);
    assert_eq!(rendered.matches("    Stages (static evidence):").count(), 1);
    // The glossary no longer sits between the evidence line and the finding's
    // next step: the full legend prints once under its own header above
    // `Start here:`, so the report ends on the finding's routes (#17835), and
    // this run prints no `--legend` pointer beside the legend it already
    // shows.
    assert!(!rendered.contains("rerun with `--legend`"), "{rendered}");
    assert!(rendered.contains("  Evidence terms:\n    Stages (static evidence):"));
    let legend_at = rendered.find("  Evidence terms:\n");
    let start_at = rendered.find("Start here:\n");
    assert!(
        legend_at.is_some() && legend_at < start_at,
        "the legend closes the header, above `Start here:`\n{rendered}"
    );
    for meaning in [
        "reach = test path to changed owner",
        "infection = inputs can activate change",
        "propagation = changed effect reaches output",
        "observation = related test/assertion evidence",
        "assertion = a test assertion tells intended from wrong behavior",
        "yes = evidence found",
        "weak = partial evidence",
        "no = evidence not found",
        "unknown/opaque = analysis limited",
        "missing = a needed test input or assertion is absent",
        "not established = assertion unconfirmed",
        "not applicable = stage unused",
        // #9244 item 4: the words the Summary count line prints.
        "changed behavior = one change point ripr checked",
        "appear noticed by tests = a test appears to notice the change",
        "partly noticed = tests appear to notice it only partly",
        "reached but not noticed = linked to a test, but nothing appears to notice",
        "both can rest on a test link ripr could not confirm; the reach stage says which",
        "no test path = no test path found",
        // #9244 item 4 (leftover jargon): the remaining words the Summary
        // and Counts lines print.
        "found = listed for review",
        "suppressed by your settings = hidden by your suppression policy",
        "unclear = analysis limited, not a verdict",
        "base-side = evidence from the old code, not an edit target",
        "candidate line = changed line ripr considers",
    ] {
        assert!(rendered.contains(meaning), "missing {meaning}:\n{rendered}");
    }
    assert_eq!(rendered.matches("    Summary terms:").count(), 1);
    assert!(rendered.contains("2 lower-priority finding(s) omitted"));
    assert!(rendered.contains("more detail line(s) in --format human-full"));
    assert!(rendered.lines().all(|line| line.chars().count() <= 180));

    let mut exposed = sample_finding();
    exposed.class = ExposureClass::Exposed;
    let rendered = render(&bounded_output_with_findings(vec![exposed]));
    assert_eq!(rendered.matches("    Stages (static evidence):").count(), 1);
}

/// A strong check can observe the owner's unchanged arm while the edited
/// arm never runs. Observation is an independent signal, not infection.
#[test]
fn bounded_evidence_legend_observation_does_not_claim_changed_arm_execution() -> Result<(), String>
{
    let packet: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/python_else_arm_no_exposed_credit/expected/check.json"
    )))
    .map_err(|error| error.to_string())?;
    let findings = packet["findings"]
        .as_array()
        .ok_or("counterexample needs findings")?;
    assert_eq!(findings.len(), 1);
    let evidence = &findings[0];
    assert_eq!(evidence["classification"], "weakly_exposed");
    assert_eq!(evidence["ripr"]["infect"]["state"], "weak");
    assert_eq!(evidence["ripr"]["observe"]["state"], "yes");
    assert_eq!(evidence["ripr"]["discriminate"]["state"], "weak");
    assert_eq!(
        evidence["related_tests"][0]["oracle"],
        "assert sign(5) == 1"
    );
    let owner_source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/python_else_arm_no_exposed_credit/input/src/sign.py"
    ));
    let test_source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/python_else_arm_no_exposed_credit/input/tests/test_sign.py"
    ));
    assert!(owner_source.contains("if x > 0:\n        return 1\n    else:\n        return -2"));
    assert!(test_source.contains("assert sign(5) == 1"));
    let input = evidence["activation"]["observed_values"][0]["value"]
        .as_str()
        .and_then(|value| value.strip_prefix("x = "))
        .ok_or("counterexample needs its observed argument")?
        .parse::<i64>()
        .map_err(|error| error.to_string())?;
    assert!(
        input > 0,
        "the observed call must take the unchanged if arm"
    );

    let summary = |name: &str| {
        evidence["ripr"][name]["summary"]
            .as_str()
            .ok_or_else(|| format!("counterexample needs {name} summary"))
    };
    assert!(summary("infect")?.contains("changed line never executes"));
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.probe.family = ProbeFamily::ReturnValue;
    finding.probe.expression = "return -2".to_string();
    finding.ripr.reach = stage(StageState::Yes, Confidence::Low, summary("reach")?);
    finding.ripr.infect = stage(StageState::Weak, Confidence::Low, summary("infect")?);
    finding.ripr.propagate = stage(StageState::Yes, Confidence::Low, summary("propagate")?);
    finding.ripr.reveal.observe = stage(StageState::Yes, Confidence::Low, summary("observe")?);
    finding.ripr.reveal.discriminate =
        stage(StageState::Weak, Confidence::Low, summary("discriminate")?);
    finding.related_tests[0].oracle = Some("assert sign(5) == 1".to_string());
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "not (x > 0)".to_string(),
        reason: "every observed input takes the unchanged if arm".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &RiprConfig::default(),
        Path::new("."),
        &[],
    );
    assert!(digest.contains(
        "  Evidence: reach yes · infection weak · propagation yes · observation yes · assertion weak\n"
    ));
    // The definition lives in the once-per-report legend block, not the digest.
    let legend = super::sections::evidence_legend_block(&RiprConfig::default())
        .ok_or("first-run legend block must render")?;
    assert!(legend.contains("observation = related test/assertion evidence"));
    assert!(!legend.contains("observation = assertion observes changed effect"));
    // That first-run block is the definition, so the digest points at
    // `--legend` only on later runs, which print no block.
    assert!(!digest.contains("Terms: rerun with `--legend`"), "{digest}");
    let mut pointer_config = RiprConfig::default();
    pointer_config.reports.human_legend = crate::config::HumanLegend::Pointer;
    let repeat = super::sections::render_finding_digest_with_config(
        &finding,
        &pointer_config,
        Path::new("."),
        &[],
    );
    assert!(repeat.contains("Terms: rerun with `--legend`"), "{repeat}");
    Ok(())
}

/// Perl preview copies relation evidence into observe, even without an
/// assertion. Exercise that production mapper, not a stronger fake stage.
#[cfg(feature = "lang-perl")]
#[test]
fn bounded_evidence_legend_observation_allows_relation_only_preview() -> Result<(), String> {
    let mut packet: serde_json::Value = serde_json::from_str(crate::analysis::EXACT_RETURN_PACKET)
        .map_err(|error| error.to_string())?;
    assert_eq!(packet["relations"].as_array().map(Vec::len), Some(1));
    packet["oracles"] = serde_json::json!([]);
    let relation = packet["relations"][0]
        .as_object_mut()
        .ok_or("relation-only packet needs its relation")?;
    assert!(relation.remove("oracle_id").is_some());
    let text = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
    let finding = crate::analysis::only_finding(&text)?;
    assert!(!finding.related_tests.is_empty());
    assert!(
        finding
            .related_tests
            .iter()
            .all(|test| test.oracle.is_none())
    );
    assert_eq!(finding.ripr.reach.state, StageState::Yes);
    assert_eq!(finding.ripr.reveal.observe.state, StageState::Yes);
    assert_eq!(finding.ripr.infect.state, StageState::Unknown);
    assert_ne!(finding.class, ExposureClass::Exposed);
    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &RiprConfig::default(),
        Path::new("."),
        &[],
    );
    assert!(digest.contains("observation yes"));
    let legend = super::sections::evidence_legend_block(&RiprConfig::default())
        .ok_or("first-run legend block must render")?;
    assert!(legend.contains("observation = related test/assertion evidence"));
    assert!(!legend.contains("observation = assertion observes changed effect"));
    Ok(())
}

#[test]
fn bounded_evidence_legend_keeps_empty_full_and_json_surfaces() -> Result<(), String> {
    use crate::output::suppressions::{CheckSuppressionOutcome, SuppressedCheckFinding};

    let mut base_side = sample_finding();
    base_side.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    let mut unresolved = sample_finding();
    unresolved.source_currentness = crate::domain::SourceCurrentness::UnresolvedSubject;
    let mut suppressed = bounded_output_with_findings(vec![sample_finding()]);
    suppressed.suppression = Some(CheckSuppressionOutcome {
        policy_path: "policy/ripr-suppressions.toml".to_string(),
        suppressed: vec![SuppressedCheckFinding {
            finding_id: suppressed.findings[0].id.clone(),
            selector: "src/**".to_string(),
        }],
        warnings: Vec::new(),
    });
    for output in [
        bounded_output_with_findings(vec![]),
        bounded_output_with_findings(vec![base_side]),
        bounded_output_with_findings(vec![unresolved]),
        suppressed,
    ] {
        let rendered = render(&output);
        assert!(!rendered.contains("  Evidence: reach "), "{rendered}");
        assert!(
            !rendered.contains("Stages (static evidence):"),
            "{rendered}"
        );
        assert!(!rendered.contains("States: yes ="), "{rendered}");
    }

    let output = bounded_output_with_findings(vec![sample_finding()]);
    let full = super::render_full_with_config(&output, &RiprConfig::default());
    let json = crate::output::json::render(&output);
    for retained in [&full, &json] {
        assert!(!retained.contains("Stages (static evidence):"));
        assert!(!retained.contains("States: yes ="));
    }
    assert!(full.contains("propagation unknown: propagation unclear"));
    let json: serde_json::Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;
    assert_eq!(json["findings"][0]["ripr"]["propagate"]["state"], "unknown");
    Ok(())
}

/// #4324 review: the `discriminate` stage grades the strongest related
/// oracle, so a non-`exposed` finding can carry a `yes` grade while the
/// digest simultaneously names the missing discriminating input. The
/// compact token keeps the full evidence line's semantic and must not
/// read `discriminator yes` in that case.
#[test]
fn digest_compact_discriminator_token_mirrors_the_full_evidence_line() -> Result<(), String> {
    let mut finding = sample_finding();
    finding.ripr.reveal.discriminate =
        stage(StageState::Yes, Confidence::High, "strong oracle grade");
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "amount == discount_threshold".to_string(),
        reason: "no related test call uses the boundary value".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }];

    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );

    assert!(
        digest.contains(
            "  Evidence: reach yes · infection weak · propagation unknown · observation yes · assertion missing\n"
        ),
        "a yes oracle grade on a non-exposed finding must not read as a present discriminator; got:\n{digest}"
    );
    assert!(
        !digest.contains("discriminator yes"),
        "the compact line must not contradict the missing-discriminator wording; got:\n{digest}"
    );

    let legend = super::sections::evidence_legend_block(&crate::config::RiprConfig::default())
        .ok_or("the default config is a first run, so the legend block must render")?;
    assert!(
        legend.contains("missing = a needed test input or assertion is absent"),
        "{legend}"
    );
    assert!(
        !legend.contains("missing = no matching assertion in tests"),
        "{legend}"
    );

    // Missing facts also come from assertion gaps, even when the test
    // already supplies the activating input (weak_error_oracle fixture).
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "AuthError::RevokedToken".to_string(),
        reason: "No exact error variant assertion for AuthError::RevokedToken".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &RiprConfig::default(),
        Path::new("."),
        &[],
    );
    assert!(digest.contains("· assertion missing\n"), "{digest}");
    assert!(
        legend.contains("missing = a needed test input or assertion is absent"),
        "{legend}"
    );
    assert!(!legend.contains("missing = no matching assertion in tests"));

    let missing = finding.activation.missing_discriminators.clone();
    finding.activation.missing_discriminators = Vec::new();
    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &crate::config::RiprConfig::default(),
        Path::new("."),
        &[],
    );
    assert!(
        digest.contains("· assertion not established\n"),
        "without a named missing discriminator the token keeps the full line's wording; got:\n{digest}"
    );

    finding.class = ExposureClass::Exposed;
    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &RiprConfig::default(),
        Path::new("."),
        &[],
    );
    assert!(digest.contains("· assertion yes\n"), "{digest}");

    finding.class = ExposureClass::WeaklyExposed;
    finding.ripr.reveal.discriminate.state = StageState::Weak;
    finding.activation.missing_discriminators = missing;
    let digest = super::sections::render_finding_digest_with_config(
        &finding,
        &RiprConfig::default(),
        Path::new("."),
        &[],
    );
    assert!(digest.contains("· assertion weak\n"), "{digest}");
    Ok(())
}

// RIPR-SPEC-0115: a transitive-reach witness line in `evidence` (recognized
// by the shared prefix) renders as a concrete "Where to look" pointer.
#[test]
fn human_output_surfaces_transitive_reach_witness_as_where_to_look() {
    let mut finding = sample_finding();
    finding.evidence.push(
        "For example, the test `test_uses_outer` (tests/it.rs:12) calls `outer`, an entry \
             point that may lead here. Inspect it to judge whether this change is observed."
            .to_string(),
    );
    let output = render_finding(&finding);
    assert!(output.contains("Where to look\n"));
    assert!(output.contains("the test `test_uses_outer` (tests/it.rs:12) calls `outer`"));
    assert!(output.contains("may lead here"));
}

#[test]
fn human_output_surfaces_static_limitation_detail() {
    let mut finding = sample_finding();
    finding.evidence.extend([
        "limitation_last_established_edge: test `test_uses_outer` (tests/it.rs:12) -> entry `outer`".to_string(),
        "limitation_first_unresolved_edge: entry `outer` -> owner `inner` through a transitive Rust helper path".to_string(),
        "limitation_analyzer_route: analysis/rust-public-api-transitive-reach".to_string(),
        "limitation_non_claim: named limitation only; ripr cannot confirm or deny that this path observes the change".to_string(),
    ]);

    let output = render_finding(&finding);

    assert!(output.contains("Limitation detail\n"));
    assert!(output.contains(
        "  last established edge: test `test_uses_outer` (tests/it.rs:12) -> entry `outer`\n"
    ));
    assert!(output.contains(
        "  first unresolved edge: entry `outer` -> owner `inner` through a transitive Rust helper path\n"
    ));
    assert!(output.contains("  analyzer route: analysis/rust-public-api-transitive-reach\n"));
    assert!(output.contains(
        "  non-claim: named limitation only; ripr cannot confirm or deny that this path observes the change\n"
    ));
}

// No witness line -> no "Where to look" section (fail-closed: only render
// when the limitation actually named a witness).
#[test]
fn human_output_omits_where_to_look_without_witness() {
    let output = render_finding(&sample_finding());
    assert!(!output.contains("Where to look"));
}

fn add_perl_preview_card_inputs(finding: &mut Finding) {
    finding.id = "probe:lib_My_App_pm:8:perl_return".to_string();
    finding.canonical_gap = Some(FindingCanonicalGap {
        id: "gap:perl:lib/My/App.pm:My::App::discount:return_value:exact_return_assertion:return_value"
            .to_string(),
        language: "perl".to_string(),
        file: "lib/My/App.pm".to_string(),
        owner: "perl:lib/My/App.pm::My::App::discount".to_string(),
        behavior_kind: "return_value".to_string(),
        probe_kind: "exact_return_assertion".to_string(),
        normalized_discriminator: "return_value".to_string(),
    });
    finding.probe = Probe {
        before_condition: None,
        id: ProbeId("probe:lib_My_App_pm:8:perl_return".to_string()),
        location: SourceLocation::new("lib/My/App.pm", 8, 5),
        owner: Some(SymbolId(
            "perl:lib/My/App.pm::My::App::discount".to_string(),
        )),
        family: ProbeFamily::ReturnValue,
        delta: DeltaKind::Value,
        before: Some("return $price".to_string()),
        after: Some("return $discounted".to_string()),
        expression: "return $discounted".to_string(),
        expected_sinks: vec!["return_value".to_string()],
        required_oracles: vec!["exact_return_assertion".to_string()],
    };
    finding.class = ExposureClass::WeaklyExposed;
    finding.ripr = RiprEvidence {
        reach: stage(
            StageState::Yes,
            Confidence::Medium,
            "Perl fact packet links the related test to the changed owner",
        ),
        infect: stage(
            StageState::Yes,
            Confidence::Medium,
            "Changed return value reaches the owner result",
        ),
        propagate: stage(
            StageState::Yes,
            Confidence::Medium,
            "Return value can propagate to Test::More assertion",
        ),
        reveal: RevealEvidence {
            observe: stage(
                StageState::Yes,
                Confidence::Medium,
                "Related test reaches the changed owner",
            ),
            discriminate: stage(
                StageState::Weak,
                Confidence::Medium,
                "Exact return discriminator is missing",
            ),
        },
    };
    finding.confidence = 0.8;
    finding.evidence = vec![
        "perl_packet_id: perl-preview:gap-return".to_string(),
        "perl_repair_kind: add_exact_return_assertion".to_string(),
        "perl_target_test_shape: Test::More exact_return_assertion".to_string(),
        "perl_suggested_test_location: t/app.t::discount_smoke".to_string(),
        "perl_suggested_assertion: assert the exact returned `return_value` value".to_string(),
        "perl_verify_command: prove t/app.t".to_string(),
        "perl_receipt_command: ripr agent receipt --root . --verify-json target/ripr/workflow/agent-verify.json --seam-id perl-gap --json".to_string(),
        "perl_confidence: medium".to_string(),
        "perl_allowed_edit_boundary: t/app.t".to_string(),
        "perl_forbidden_edit_boundary: lib/My/App.pm, badges/ripr-plus.json".to_string(),
        "perl_stop_if: perl-lsp packet status changes".to_string(),
        "perl_must_not_change: do not edit Perl production code".to_string(),
        "raw_evidence_ref: leg=perl_change;file=lib/My/App.pm;line=8;kind=perl_change;source_id=change:lib/My/App.pm:8:return;owner=perl:lib/My/App.pm::My::App::discount;sample=return $discounted".to_string(),
        "raw_evidence_ref: leg=perl_oracle;file=t/app.t;line=7;kind=perl_oracle;source_id=oracle:t/app.t:7:is;owner=perl:lib/My/App.pm::My::App::discount;sample=is(discount(...), 90)".to_string(),
    ];
    finding.missing = vec!["return_value".to_string()];
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "return_value".to_string(),
        reason: "Related Perl test reaches the owner but lacks an exact return discriminator"
            .to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    finding.related_tests = vec![RelatedTest {
        name: "discount_smoke".to_string(),
        file: PathBuf::from("t/app.t"),
        line: 7,
        oracle: Some("ok(discount(...))".to_string()),
        oracle_kind: OracleKind::SmokeOnly,
        oracle_strength: OracleStrength::Weak,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }];
    finding.recommended_next_step = Some("Add a focused Perl assertion.".to_string());
    finding.language = Some(LanguageId::Perl);
    finding.language_status = Some(LanguageStatus::Preview);
}

#[test]
fn discriminator_line_never_says_yes_for_a_non_exposed_finding() {
    // CLI parity with the editor hover (#4419): a strong related oracle
    // on a weakly_exposed finding must not read as "discriminator yes".
    use crate::output::discriminator_line::discriminator_evidence_line;
    let mut finding = sample_finding();
    finding.ripr.reveal.discriminate =
        stage(StageState::Yes, Confidence::High, "Strong oracle found");
    assert_eq!(
        discriminator_evidence_line(&finding),
        "discriminator missing: `enabled == false`; related oracle: Strong oracle found"
    );
    finding.activation.missing_discriminators.clear();
    assert_eq!(
        discriminator_evidence_line(&finding),
        "discriminator not established (weakly_exposed); related oracle: Strong oracle found"
    );
    finding.class = ExposureClass::Exposed;
    assert_eq!(
        discriminator_evidence_line(&finding),
        "discriminator yes: Strong oracle found"
    );
}

#[test]
fn human_evidence_spells_the_unconfirmed_observation_in_words() {
    // #9244: the producer's `(observation_unverified)` marker stays the
    // machine value in the stage summary (JSON keys on it); the human
    // window says the same thing without the raw token.
    use crate::output::discriminator_line::discriminator_evidence_line;
    let marker = "Discriminator unconfirmed: no assertion text references this probe's changed expression (observation_unverified)";
    let mut finding = sample_finding();
    finding.ripr.reveal.discriminate = stage(StageState::Weak, Confidence::Medium, marker);
    finding.ripr.reveal.observe = stage(
        StageState::Yes,
        Confidence::Medium,
        "Observed; the changed value is never named (observation_unverified)",
    );

    // Machine side: the shared line and the stage summary keep the token.
    assert!(
        discriminator_evidence_line(&finding).contains("(observation_unverified)"),
        "machine value must stay in the shared line"
    );
    assert!(
        finding
            .ripr
            .reveal
            .discriminate
            .summary
            .contains("(observation_unverified)")
    );

    let rendered = render_finding(&finding);
    assert!(
        !rendered.contains("observation_unverified"),
        "human output leaked the raw token:\n{rendered}"
    );
    assert!(
        rendered.contains(
            "discriminator weak: Discriminator unconfirmed: no assertion text references the changed expression\n"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains("observation yes: Observed; the changed value is never named\n"),
        "{rendered}"
    );
}

#[test]
fn shared_evidence_rows_spell_the_unconfirmed_observation_in_words() {
    // #9244: the grouped catalogue rows apply the same rewrite as the
    // per-finding lines; the stage summary keeps the machine marker.
    let marker = "Discriminator unconfirmed: no assertion text references this probe's changed expression (observation_unverified)";
    let mut finding = sample_finding();
    finding.ripr.reveal.discriminate = stage(StageState::Weak, Confidence::Medium, marker);
    finding.ripr.reveal.observe = stage(
        StageState::Yes,
        Confidence::Medium,
        "Observed; the changed value is never named (observation_unverified)",
    );
    assert!(
        finding
            .ripr
            .reveal
            .discriminate
            .summary
            .contains("(observation_unverified)")
    );

    let rendered = super::evidence_lines::evidence_path_entries(&finding, false, None)
        .into_iter()
        .map(|entry| entry.text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !rendered.contains("observation_unverified"),
        "shared evidence rows leaked the raw token:\n{rendered}"
    );
    assert!(
        rendered.contains(
            "discriminator weak: Discriminator unconfirmed: no assertion text references this probe's changed expression"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains("observation yes: Observed; the changed value is never named"),
        "{rendered}"
    );
}

#[test]
fn plain_stop_condition_rewrites_only_the_known_producer_form() {
    use super::evidence_lines::plain_stop_condition;
    // #12214: editor text says "missing check"; the producer string itself
    // stays the JSON/agent contract, so only the exact form is rewritten.
    assert_eq!(
        plain_stop_condition(
            "Stop if the expected value for the missing discriminator is ambiguous."
        ),
        "Stop if the expected value for the missing check is ambiguous."
    );
    for unchanged in [
        "Stop if imports, fixtures, or test setup cannot call the changed owner.",
        "Stop if the related test belongs to another package.",
        "Stop if the expected value for the missing discriminator `x` is ambiguous.",
    ] {
        assert_eq!(plain_stop_condition(unchanged), unchanged);
    }
}

#[test]
fn plain_repair_card_user_wording_rewrites_known_producer_phrases_only() {
    use super::evidence_lines::plain_repair_card_user_wording;
    assert_eq!(
        plain_repair_card_user_wording("repair readiness for this seam"),
        "repair readiness for this spot"
    );
    assert!(
        plain_repair_card_user_wording(
            "instruction unavailable exposes no witness-derived assertion on this card (the card's witness pass is diff-scoped and no finding names this seam in the current analysis), but the seam is repair-ready and the bounded repair route still exists: rerun `agent repair --seam-id seam:demo --phase before`, the command the pilot step printed for this seam"
        )
        .contains("names this spot")
    );
    assert!(
        plain_repair_card_user_wording(
            "instruction unavailable exposes no witness-derived assertion on this card (the card's witness pass is diff-scoped and no finding names this seam in the current analysis), but the seam is repair-ready and the bounded repair route still exists: rerun `agent repair --seam-id seam:demo --phase before`, the command the pilot step printed for this seam"
        )
        .contains("--seam-id seam:demo")
    );
}

#[test]
fn plain_observation_wording_handles_each_producer_form() {
    use super::evidence_lines::plain_observation_wording;
    assert_eq!(
        plain_observation_wording(
            "Discriminator unconfirmed: no assertion text references this probe's changed expression (observation_unverified)"
        ),
        "Discriminator unconfirmed: no assertion text references this probe's changed expression"
    );
    assert_eq!(
        plain_observation_wording(
            "A strong Python oracle reaches `kind`, but static evidence does not place a related test input inside the guarding arm `case _`; every observed input leaves the changed line unexecuted (observation_unverified). Add a test input that satisfies the guarding condition."
        ),
        "A strong Python oracle reaches `kind`, but static evidence does not place a related test input inside the guarding arm `case _`; every observed input leaves the changed line unexecuted. Add a test input that satisfies the guarding condition."
    );
    assert_eq!(
        plain_observation_wording(
            "A strong Python oracle reaches `f`, but every strong assertion reads its result only through a further method call, so the edited value is not observed (observation_unverified). gap reason."
        ),
        "A strong Python oracle reaches `f`, but every strong assertion reads its result only through a further method call, so the edited value is not observed. gap reason."
    );
    assert_eq!(
        plain_observation_wording(
            "TypeScript preview adapter: strong oracle found but no assertion's observed_expression flows from the changed sub-expression; observation_unverified — discriminate unknown."
        ),
        "TypeScript preview adapter: strong oracle found but no assertion's observed_expression flows from the changed sub-expression; the observation is unconfirmed — discriminate unknown."
    );
    assert_eq!(
        plain_observation_wording("Strong oracle found"),
        "Strong oracle found"
    );
}

// #9929: the human Weakness list drops the producer marker from the
// Python adapter's reason text, the JSON `missing` list keeps it, and an
// entry that merely embeds the token as source text is left alone.
#[test]
fn weakness_list_drops_producer_marker_but_keeps_embedded_token_and_json() -> Result<(), String> {
    let producer = "A strong Python oracle reaches `kind`, but static evidence does not place a related test input inside the guarding arm `case _`; every observed input leaves the changed line unexecuted (observation_unverified). Add a test input that satisfies the guarding condition.";
    let embedded = "missing proof: `raise ValueError(\"observation_unverified\")`.";
    let mut finding = sample_finding();
    finding.activation.missing_discriminators.clear();
    finding.missing = vec![producer.to_string(), embedded.to_string()];
    let lines = super::evidence_lines::weakness_lines(&finding);
    let expected_producer = "A strong Python oracle reaches `kind`, but static evidence does not place a related test input inside the guarding arm `case _`; every observed input leaves the changed line unexecuted. Add a test input that satisfies the guarding condition.";
    assert_eq!(
        lines,
        vec![expected_producer.to_string(), embedded.to_string()],
        "{lines:?}"
    );
    let full = render_finding(&finding);
    if full.contains("(observation_unverified)") {
        return Err(format!("rendered Weakness kept the marker:\n{full}"));
    }
    if finding.missing[0] != producer {
        return Err("the structured missing list must keep the machine marker".to_string());
    }
    Ok(())
}

#[test]
fn plain_observation_wording_never_modifies_embedded_source_text() {
    use super::evidence_lines::plain_observation_wording;
    // Token mid-summary, single backtick before it, paired backticks around
    // the whole message, and a longer identifier: none is a producer form.
    for text in [
        "missing proof: `observation_unverified == threshold`.",
        "missing proof: `check_observation_unverified_count == threshold`.",
        "Python preview adapter found no strong discriminator; missing proof: `raise ValueError(\"`observation_unverified\")`.",
        "see `a (observation_unverified) b` for details",
        "`missing proof: observation_unverified == threshold`",
        "no flow; observation_unverified mid-summary prose",
        "(observation_unverified) first",
    ] {
        assert_eq!(plain_observation_wording(text), text, "{text}");
    }
    // The producer-appended suffix after embedded source is still removed.
    assert_eq!(
        plain_observation_wording("x `observation_unverified` y (observation_unverified)"),
        "x `observation_unverified` y"
    );
}

#[test]
fn plain_wording_leaves_backticked_source_literals_alone() {
    use crate::domain::{ExposureClass, MissingDiscriminatorFact};
    let mut finding = sample_finding();
    finding.class = ExposureClass::WeaklyExposed;
    finding.ripr.reveal.discriminate = stage(
        StageState::Yes,
        Confidence::Medium,
        "Strong oracle (observation_unverified)",
    );
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "observation_unverified".to_string(),
        reason: "r".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    let rendered = super::evidence_lines::evidence_path_lines(
        &finding,
        super::evidence_lines::JsonPointerWording::CheckFlag,
    )
    .join("\n");
    assert!(
        rendered.contains(
            "discriminator missing: `observation_unverified`; related oracle: Strong oracle"
        ),
        "{rendered}"
    );
    assert!(!rendered.contains("(observation_unverified)"), "{rendered}");
}

/// #14038: the literal evidence lines are skipped once flow, related-test
/// or source-value rows exist, which used to drop the one line saying why
/// an assertion was not credited from the full report and `explain`.
#[test]
fn evidence_path_keeps_the_assertion_not_credited_reason_beside_flow_rows() {
    let note = format!(
        "{}`assert_eq!` in checks_weight at tests/w.rs:3: the assertion is inside an `if` branch",
        crate::domain::ASSERTION_NOT_CREDITED_PREFIX
    );
    let mut finding = sample_finding();
    assert!(!finding.flow_sinks.is_empty(), "fixture has a flow sink");
    let path = |finding: &Finding| {
        super::evidence_lines::evidence_path_lines(
            finding,
            super::evidence_lines::JsonPointerWording::CheckFlag,
        )
    };
    assert!(!path(&finding).iter().any(|line| line == &note));
    finding.evidence = vec!["unrelated literal evidence".to_string(), note.clone()];
    let lines = path(&finding);
    assert_eq!(
        lines.iter().filter(|line| *line == &note).count(),
        1,
        "{lines:?}"
    );
    assert!(
        !lines
            .iter()
            .any(|line| line == "unrelated literal evidence"),
        "only the not-credited reason is kept beside the other rows: {lines:?}"
    );
}

pub(super) fn bounded_output_with_findings(findings: Vec<Finding>) -> CheckOutput {
    let count = findings.len();
    CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: count,
            findings: count,
            weakly_exposed: count,
            ..Summary::default()
        },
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

pub(super) fn sample_finding() -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:sample.rs:7:predicate".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:sample.rs:7:predicate".to_string()),
            location: SourceLocation::new("src/sample.rs", 7, 3),
            owner: None,
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: Some("if enabled".to_string()),
            after: Some("if disabled".to_string()),
            expression: "enabled".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: stage(StageState::Yes, Confidence::High, "reaches test"),
            infect: stage(StageState::Weak, Confidence::Medium, "weak mutation"),
            propagate: stage(StageState::Unknown, Confidence::Low, "propagation unclear"),
            reveal: RevealEvidence {
                observe: stage(StageState::Yes, Confidence::High, "observed"),
                discriminate: stage(StageState::No, Confidence::Medium, "no discriminator"),
            },
        },
        confidence: 0.7,
        evidence: vec![],
        missing: vec!["missing strong oracle".to_string()],
        flow_sinks: vec![FlowSinkFact {
            kind: FlowSinkKind::ReturnValue,
            text: "disabled_result".to_string(),
            line: 8,
            owner: None,
        }],
        activation: ActivationEvidence {
            observed_values: vec![ValueFact {
                line: 22,
                text: "sample(false)".to_string(),
                value: "enabled = false".to_string(),
                context: ValueContext::FunctionArgument,
            }],
            missing_discriminators: vec![MissingDiscriminatorFact {
                value: "enabled == false".to_string(),
                reason: "related tests do not use the changed value".to_string(),
                flow_sink: None,
                shape: DiscriminatorShape::Boundary,
                drafted_boundary: None,
            }],
        },
        stop_reasons: vec![],
        related_tests_matched_total: None,
        related_tests: vec![RelatedTest {
            name: "test_handles_disabled".to_string(),
            file: PathBuf::from("tests/sample.rs"),
            line: 22,
            oracle: Some("assert_eq!(actual, expected)".to_string()),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }],
        recommended_next_step: Some("Add assertion for disabled path result.".to_string()),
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

pub(super) fn unknown_finding() -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:src_lib_rs:1:static_unknown".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib_rs:1:static_unknown".to_string()),
            location: SourceLocation::new("src/lib.rs", 1, 1),
            owner: None,
            family: ProbeFamily::StaticUnknown,
            delta: DeltaKind::Unknown,
            before: None,
            after: None,
            expression: "unknown syntax".to_string(),
            expected_sinks: vec![],
            required_oracles: vec![],
        },
        class: ExposureClass::StaticUnknown,
        ripr: RiprEvidence {
            reach: unknown_stage("No stable syntax owner"),
            infect: unknown_stage("Changed syntax is not mapped to a probe"),
            propagate: unknown_stage("No propagation model is available"),
            reveal: RevealEvidence {
                observe: unknown_stage("No observation model is available"),
                discriminate: unknown_stage("No discriminator model is available"),
            },
        },
        confidence: 0.2,
        evidence: vec![],
        missing: vec![],
        flow_sinks: vec![],
        activation: ActivationEvidence::default(),
        stop_reasons: vec![],
        related_tests_matched_total: None,
        related_tests: vec![],
        recommended_next_step: Some("Escalate to real mutation testing.".to_string()),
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

fn stage(state: StageState, confidence: Confidence, summary: &str) -> StageEvidence {
    StageEvidence::new(state, confidence, summary)
}

fn unknown_stage(summary: &str) -> StageEvidence {
    stage(StageState::Unknown, Confidence::Low, summary)
}

// RIPR-SPEC-0082 tests: preview-language disclosure honesty
#[test]
fn render_emits_preview_disclosure_when_typescript_files_in_scope() {
    let output = CheckOutput {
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
            sample_paths: vec!["src/discount.ts".to_string(), "src/pricing.ts".to_string()],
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
        dispatched_preview_languages: vec!["typescript".to_string()],

        analyzed_revisions: None,
    };

    let rendered = render(&output);

    assert!(
        rendered.contains("2 TypeScript files analyzed under preview support"),
        "expected preview disclosure in output; got:\n{rendered}"
    );
    assert!(
        rendered.contains("preview evidence is advisory"),
        "expected advisory note; got:\n{rendered}"
    );
    assert!(
        rendered.contains("not an all-clear"),
        "expected honesty note; got:\n{rendered}"
    );
}

/// #13618: the not-enabled Python note renders the typed nested packages:
/// it picks the package holding the changed files, lists without picking
/// when none holds them, prints a path correct from the caller's cwd, and
/// adds nothing when the pipeline found no nested packages.
#[test]
fn render_python_not_enabled_note_uses_typed_nested_packages() {
    if !cfg!(feature = "lang-python") {
        return;
    }
    let render_with = |root: &str, packages: &[&str], sample: &str| {
        render(&CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.1".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from(root),
            base: None,
            summary: Summary::default(),
            findings: vec![],
            preview_language_advisories: vec![PreviewLanguageAdvisory {
                language: "python".to_string(),
                file_count: 1,
                sample_paths: vec![sample.to_string()],
                changed_paths: Vec::new(),
                javascript_file_count: 0,
                enabled: false,
                nested_packages: packages.iter().map(|p| p.to_string()).collect(),
            }],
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
        })
    };
    let packages = ["services/a", "services/b"];
    use crate::agent::loop_commands::{bound_root_path, root_path_display, shell_arg};
    let picked = render_with(".", &packages, "services/b/src/calc.py");
    // Spelled through the same helpers so the expectation holds for any
    // cwd and host separator.
    let expected = format!(
        "ripr check --root {}`",
        shell_arg(&root_path_display(&bound_root_path(Path::new(
            "services/b"
        ))))
    );
    assert!(
        picked.contains(&expected),
        "must pick the changed package under the bound cwd; got:\n{picked}"
    );
    assert!(
        !picked.contains("services/a`.") && !picked.contains("--root services/"),
        "got:\n{picked}"
    );
    // `/work/mono` is only absolute off Windows (no drive prefix).
    if !cfg!(windows) {
        let absolute = render_with("/work/mono", &packages, "services/a/x.py");
        assert!(
            absolute.contains("ripr check --root /work/mono/services/a`"),
            "got:\n{absolute}"
        );
        // A hostile directory name must arrive shell-quoted (security).
        let hostile = render_with("/work/mono", &["$(touch pwned)"], "$(touch pwned)/x.py");
        assert!(
            hostile.contains("--root '/work/mono/$(touch pwned)'`"),
            "got:\n{hostile}"
        );
    }
    let unmatched = render_with(".", &packages, "tools/x.py");
    assert!(
        unmatched.contains("`services/a`, `services/b`")
            && unmatched.contains("--root <package>")
            && !unmatched.contains("--root services/"),
        "got:\n{unmatched}"
    );
    let none = render_with(".", &[], "services/a/x.py");
    assert!(!none.contains("--root"), "got:\n{none}");
    // #17537: the one-package hint says the other packages' tests go unread.
    assert!(
        picked.contains("`; tests in the other packages are then not read."),
        "got:\n{picked}"
    );
}

/// #17537: changes in two nested packages name both and point back at
/// enabling Python at this root; no single `--root <package>` is offered.
#[test]
fn render_python_not_enabled_note_names_every_changed_package() {
    if !cfg!(feature = "lang-python") {
        return;
    }
    let mut output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("."),
        base: None,
        summary: Summary::default(),
        findings: vec![],
        preview_language_advisories: vec![PreviewLanguageAdvisory {
            language: "python".to_string(),
            file_count: 2,
            sample_paths: vec![
                "services/a/src/x.py".to_string(),
                "services/b/src/y.py".to_string(),
            ],
            changed_paths: vec![
                "services/a/src/x.py".to_string(),
                "services/b/src/y.py".to_string(),
            ],
            javascript_file_count: 0,
            enabled: false,
            nested_packages: vec!["services/a".to_string(), "services/b".to_string()],
        }],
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
    };
    let rendered = render(&output);
    assert!(
        rendered.contains("Your changes are in `services/a`, `services/b`;"),
        "got:\n{rendered}"
    );
    assert!(!rendered.contains("ripr check --root "), "got:\n{rendered}");
    output.preview_language_advisories[0].sample_paths = vec!["services/b/src/y.py".to_string()];
    output.preview_language_advisories[0].changed_paths = vec!["services/b/src/y.py".to_string()];
    let one = render(&output);
    assert!(!one.contains("Your changes are in"), "got:\n{one}");
}

#[test]
fn render_emits_preview_disclosure_when_python_files_in_scope() {
    let output = CheckOutput {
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
            language: "python".to_string(),
            file_count: 3,
            sample_paths: vec!["app/main.py".to_string()],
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
        dispatched_preview_languages: vec!["python".to_string()],

        analyzed_revisions: None,
    };

    let rendered = render(&output);

    assert!(
        rendered.contains("3 Python files analyzed under preview support"),
        "expected python preview disclosure; got:\n{rendered}"
    );
    assert!(
        rendered.contains("not an all-clear"),
        "expected honesty note; got:\n{rendered}"
    );

    // With a finding the result is not empty, so the empty-result caveat
    // would be false; the note keeps the advisory framing instead.
    let with_finding = CheckOutput {
        findings: vec![sample_finding()],
        ..output
    };
    let rendered = render(&with_finding);
    assert!(
        rendered.contains("3 Python files analyzed under preview support")
            && rendered.contains("Treat its findings as advisory.")
            && !rendered.contains("An empty result here"),
        "non-empty run must not carry the empty-result caveat; got:\n{rendered}"
    );
}

#[test]
fn render_omits_preview_disclosure_for_pure_rust_scope() {
    let output = CheckOutput {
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
    };

    let rendered = render(&output);

    assert!(
        !rendered.contains("preview support"),
        "pure-Rust scope must not emit preview note; got:\n{rendered}"
    );
    assert!(
        !rendered.contains("preview adapter") && !rendered.contains("not an all-clear"),
        "pure-Rust scope must not emit honesty note; got:\n{rendered}"
    );
}

#[test]
fn render_preview_disclosure_count_matches_advisory_file_count() {
    // The file_count in the advisory must appear verbatim in the disclosure line.
    let output = CheckOutput {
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
            file_count: 7,
            sample_paths: vec!["src/lib.ts".to_string()],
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
        dispatched_preview_languages: vec!["typescript".to_string()],

        analyzed_revisions: None,
    };

    let rendered = render(&output);

    assert!(
        rendered.contains("7 TypeScript files analyzed under preview support"),
        "expected file_count=7 in disclosure; got:\n{rendered}"
    );
}

#[test]
fn render_emits_singular_perl_disclosure_when_adapter_disabled() {
    // The #2104 case: one Perl file in the diff but the adapter
    // is NOT enabled. The empty result must be broken by a disclosure that
    // says the files were not analyzed.
    let output = CheckOutput {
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
            language: "perl".to_string(),
            file_count: 1,
            sample_paths: vec!["lib/Pricing.pm".to_string()],
            changed_paths: Vec::new(),
            javascript_file_count: 0,
            enabled: false,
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
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    };

    let rendered = render(&output);

    assert!(
        rendered.contains("this diff contains 1 Perl file"),
        "expected not-enabled disclosure; got:\n{rendered}"
    );
    assert!(
        rendered.contains("so these files were not analyzed"),
        "expected not-analyzed wording; got:\n{rendered}"
    );
    assert!(
        rendered.contains("not an all-clear"),
        "expected honesty note; got:\n{rendered}"
    );
    if cfg!(feature = "lang-perl") {
        // Adapter compiled in: the ripr.toml edit is real, but it is not
        // sufficient on its own — a fact packet/exporter is still needed.
        assert!(
            rendered.contains("[languages]\nenabled = [\"perl\"]"),
            "a non-Rust root must not be told to enable Rust; got:\n{rendered}"
        );
        assert!(
            !rendered.contains(r#""rust""#),
            "default rust must not leak into a Perl-only tip; got:\n{rendered}"
        );
        assert!(
            rendered.contains("Perl also needs a fact packet"),
            "expected exporter prerequisite; got:\n{rendered}"
        );
    } else {
        // Adapter NOT compiled in: following a ripr.toml hint makes
        // `ripr check` exit 2 (config rejects `perl`), so the note must
        // not offer it and must name both real prerequisites.
        assert!(
            rendered.contains("not compiled into this ripr binary"),
            "expected not-compiled disclosure; got:\n{rendered}"
        );
        assert!(
            !rendered.contains("Enable it in ripr.toml")
                && !rendered.contains("enabled = [\"perl\"]")
                && !rendered.contains("enabled = [\"rust\", \"perl\"]"),
            "must not advise a ripr.toml edit this binary rejects; got:\n{rendered}"
        );
        for required in [
            "cargo install ripr --features lang-perl",
            "`perl-ripr-facts`",
            "not yet published",
        ] {
            assert!(
                rendered.contains(required),
                "expected `{required}` in recovery; got:\n{rendered}"
            );
        }
    }
    // Must NOT use the enabled wording.
    assert!(
        !rendered.contains("analyzed under preview support"),
        "not-enabled case must not claim analysis ran; got:\n{rendered}"
    );
}

#[test]
fn render_not_enabled_disclosure_includes_language_specific_toml_block() {
    // Verify the copy-paste block uses the actual language name, not a
    // hardcoded string. This covers the Python path; Perl is covered by
    // render_emits_singular_perl_disclosure_when_adapter_disabled.
    let output = CheckOutput {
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
            language: "python".to_string(),
            file_count: 3,
            sample_paths: vec!["app/models.py".to_string()],
            changed_paths: Vec::new(),
            javascript_file_count: 0,
            enabled: false,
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
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    };

    let rendered = render(&output);

    assert!(
        !rendered.contains(r#"enabled = ["rust", "typescript"]"#),
        "python advisory must not mention typescript; got:\n{rendered}"
    );
    if cfg!(feature = "lang-python") {
        assert!(
            rendered.contains(r#"enabled = ["python"]"#),
            "expected python-specific copy-paste TOML block without rust; got:\n{rendered}"
        );
        assert!(
            !rendered.contains(r#""rust""#),
            "a non-Rust root must not be told to enable Rust; got:\n{rendered}"
        );
    } else {
        // Adapter NOT compiled in: config load rejects `python`, so the
        // note names the rebuild instead of a TOML edit (#4252).
        assert!(
            rendered.contains("The Python adapter is not compiled into this ripr binary")
                && rendered.contains("rebuild ripr with Cargo feature `lang-python`"),
            "expected not-compiled Python disclosure; got:\n{rendered}"
        );
        assert!(
            !rendered.contains(r#"enabled = ["python"]"#)
                && !rendered.contains(r#"enabled = ["rust", "python"]"#),
            "must not advise a ripr.toml edit this binary rejects; got:\n{rendered}"
        );
    }
}

#[cfg(feature = "lang-python")]
#[test]
fn render_not_enabled_disclosure_keeps_rust_when_root_has_rust_markers() -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-check-tip-rust-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).map_err(|err| format!("create rust root: {err}"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"mixed\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|err| format!("write Cargo.toml: {err}"))?;
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: root.clone(),
        base: None,
        summary: Summary::default(),
        findings: vec![],
        preview_language_advisories: vec![PreviewLanguageAdvisory {
            language: "python".to_string(),
            file_count: 1,
            sample_paths: vec!["app/models.py".to_string()],
            changed_paths: Vec::new(),
            javascript_file_count: 0,
            enabled: false,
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
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    };
    let rendered = render(&output);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        rendered.contains(r#"enabled = ["rust", "python"]"#),
        "mixed repos keep rust in the check tip; got:\n{rendered}"
    );
    Ok(())
}

#[test]
fn render_finding_normalizes_backslash_location_path_to_forward_slash() {
    // Proves sections.rs uses display_path: Windows-style .\\src\\pricing.ts
    // must render as src/pricing.ts in the WARNING line.
    let mut finding = sample_finding();
    finding.probe.location = SourceLocation::new(PathBuf::from(r"src\pricing.ts"), 10, 1);

    let rendered = render_finding(&finding);

    // On Unix a backslash is a file-name byte, spelled `%5C` (#15908).
    let expected = if cfg!(unix) {
        "src%5Cpricing.ts:10"
    } else {
        "src/pricing.ts:10"
    };
    assert!(
        rendered.contains(expected),
        "expected {expected} in human output; got:\n{rendered}"
    );
    assert!(
        !rendered.contains(r"src\pricing.ts"),
        "backslash path must not appear in human output; got:\n{rendered}"
    );
}

#[test]
fn render_finding_normalizes_backslash_related_test_path_to_forward_slash() {
    // Proves evidence_lines.rs uses display_path: related test file with
    // backslashes must appear as forward-slash in the evidence lines.
    let mut finding = sample_finding();
    finding.related_tests[0].file = PathBuf::from(r"tests\sample.rs");

    let rendered = render_finding(&finding);

    // On Unix a backslash is a file-name byte, spelled `%5C` (#15908).
    let expected = if cfg!(unix) {
        "tests%5Csample.rs:"
    } else {
        "tests/sample.rs:"
    };
    assert!(
        rendered.contains(expected),
        "expected {expected} in human evidence; got:\n{rendered}"
    );
    assert!(
        !rendered.contains(r"tests\sample.rs"),
        "backslash related-test path must not appear in human output; got:\n{rendered}"
    );
}

// RIPR-SPEC-0083 tests: no-scope disclosure honesty

#[test]
fn render_emits_no_scope_guidance_when_no_scope_provided_and_empty() {
    // The cardinal case: bare `ripr check` produces an empty result.
    // `no_scope_provided: true` must emit the guidance note.
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary::default(),
        findings: vec![],
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: true,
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

    let rendered = render(&output);

    assert!(
        rendered.contains("no analysis scope was provided"),
        "expected no-scope guidance; got:\n{rendered}"
    );
    assert!(
        rendered.contains("`ripr check --base BASE`"),
        "expected --base guidance; got:\n{rendered}"
    );
    assert!(!rendered.contains("--base origin/main"));
    assert!(
        rendered.contains("does NOT mean your changed behavior is covered"),
        "expected honesty note; got:\n{rendered}"
    );
    // Canonical whole-repo route (domain::next_action): guidance names
    // `ripr pilot --root .`, the docs-canonical exploration route — not
    // --mode fast (a speed tier) and not the repo-exposure check format.
    assert!(
        rendered.contains("`ripr pilot --root .`"),
        "expected pilot guidance; got:\n{rendered}"
    );
    assert!(
        !rendered.contains("--mode fast"),
        "guidance must NOT recommend --mode fast as a full-repo scan; got:\n{rendered}"
    );
}

#[test]
fn render_omits_no_scope_guidance_when_scope_provided_and_empty() {
    // Scope was provided (--diff/--base) but found 0 probes.
    // `no_scope_provided: false` must NOT emit the guidance — the result
    // is honest: that diff really had no probes.
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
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
    };

    let rendered = render(&output);

    assert!(
        !rendered.contains("no analysis scope was provided"),
        "scope-provided empty result must NOT show no-scope guidance; got:\n{rendered}"
    );
    assert!(
        !rendered.contains("does NOT mean your changed behavior is covered"),
        "scope-provided empty result must NOT show honesty note; got:\n{rendered}"
    );
}

#[test]
fn render_no_scope_guidance_uses_conservative_static_language() {
    // Verify the no-scope disclosure text uses only approved static-language
    // vocabulary. The gate bans mutation-testing runtime terms; we verify
    // the disclosure uses the approved phrasing ("does NOT mean your changed
    // behavior is covered") rather than any runtime claim.
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary::default(),
        findings: vec![],
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: true,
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

    let rendered = render(&output);

    // Confirm the actual approved honesty phrase is present.
    assert!(
        rendered.contains("does NOT mean your changed behavior is covered"),
        "expected approved honesty phrase; got:\n{rendered}"
    );
    // The disclosure is a static analysis advisory, not a runtime claim.
    assert!(
        rendered.contains("no analysis scope was provided"),
        "expected scope disclosure lead-in; got:\n{rendered}"
    );
}

#[test]
fn guidance_recommends_pilot_not_mode_fast() {
    // Canonical whole-repo route (domain::next_action): the human
    // guidance must recommend `ripr pilot --root .` for whole-repository
    // exploration, NOT --mode fast (a speed tier on the diff path, which
    // does NOT provide scope) and not the repo-exposure check format.
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary::default(),
        findings: vec![],
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: true,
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

    let rendered = render(&output);

    assert!(
        rendered.contains("`ripr pilot --root .`"),
        "guidance must recommend pilot for whole-repository exploration; got:\n{rendered}"
    );
    assert!(
        !rendered.contains("--mode fast"),
        "guidance must NOT recommend --mode fast as a full-repo-scan command; got:\n{rendered}"
    );
}

// RIPR-SPEC-0090 tests: all-no-path disclosure honesty

#[test]
fn render_emits_all_no_path_disclosure_when_all_findings_are_no_path() {
    // Primary case: findings exist but none are exposed/weak/reachable.
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            changed_rust_files: 1,
            probes: 2,
            findings: 2,
            no_static_path: 2,
            ..Summary::default()
        },
        findings: vec![unknown_finding(), unknown_finding()],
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

    let rendered = render(&output);

    assert!(
        rendered.contains("ripr found no static test path for any of the 2 changed expression(s)"),
        "expected all-no-path disclosure; got:\n{rendered}"
    );
    assert!(
        rendered.contains("not a coverage assessment"),
        "expected honesty note; got:\n{rendered}"
    );
    assert!(
        rendered.contains("A test may already exercise these changes through")
            && rendered.contains("macros, helper-call chains"),
        "expected honest untraced-test wording; got:\n{rendered}"
    );
    assert!(
        rendered.contains(
            "analyzed: 1 changed Rust file(s), 2 changed expression(s), and 0 statically linked related"
        ),
        "expected scope-count disclosure; got:\n{rendered}"
    );
}

fn python_note_output(
    summary: Summary,
    python: Option<crate::analysis::UnlinkedPythonTests>,
) -> CheckOutput {
    CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary,
        findings: vec![unknown_finding(), unknown_finding()],
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        unlinked_python_tests: python,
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

fn python_tests(at_least: bool) -> Option<crate::analysis::UnlinkedPythonTests> {
    Some(crate::analysis::UnlinkedPythonTests {
        count: 124,
        example: std::path::PathBuf::from("tests/test_x.py"),
        at_least,
    })
}

fn no_path_summary() -> Summary {
    Summary {
        changed_rust_files: 1,
        probes: 2,
        findings: 2,
        no_static_path: 2,
        ..Summary::default()
    }
}

/// #8389: the footer's lead sentence follows the finding classes. Only
/// `no_static_path` asserts an absent path; a mix names both counts and an
/// all-unknown set never claims a path was "found" absent.
#[test]
fn all_no_path_note_lead_follows_the_classes_not_the_reach_rollup() {
    let flat = |summary: Summary| {
        render(&python_note_output(summary, None))
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let only_no_path = flat(no_path_summary());
    assert!(
        only_no_path.contains("ripr found no static test path for any of the 2 changed"),
        "{only_no_path}"
    );
    let mixed = flat(Summary {
        no_static_path: 1,
        static_unknown: 1,
        ..no_path_summary()
    });
    assert!(
        mixed.contains(
            "ripr established no static test path for any of the 2 changed expression(s) in this diff (1 found no path, 1 could not be classified)."
        ),
        "{mixed}"
    );
    assert!(!mixed.contains("ripr found no static test path"), "{mixed}");
    let unknown_only = flat(Summary {
        no_static_path: 0,
        infection_unknown: 1,
        propagation_unknown: 1,
        ..no_path_summary()
    });
    assert!(
        unknown_only.contains("ripr could not classify any of the 2 changed"),
        "{unknown_only}"
    );
    assert!(
        !unknown_only.contains("found no static test path"),
        "{unknown_only}"
    );
}

/// #6340: the closing note names Python tests ripr does not link.
#[test]
fn no_path_note_names_python_tests_when_present() {
    let rendered = render(&python_note_output(no_path_summary(), python_tests(false)));
    let flat = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains(
            "This repo also has 124 Python test file(s) (for example tests/test_x.py); ripr does not link Python tests to Rust changes, so a change they alone cover reads as no static path. Check those tests with your Python test runner, or add a Rust test that observes the behavior."
        ),
        "{rendered}"
    );
    let bounded = render(&python_note_output(no_path_summary(), python_tests(true)));
    let flat_bounded = bounded.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat_bounded.contains("at least 124 Python test file(s)"),
        "{bounded}"
    );
}

/// #6340 negatives: no Python tests, non-no_static_path findings, or no
/// changed Rust file leave the note exactly as before.
#[test]
fn no_path_note_omits_python_sentence_without_the_discriminating_facts() {
    let baseline = render(&python_note_output(no_path_summary(), None));
    assert!(!baseline.contains("Python test file"), "{baseline}");
    assert!(baseline.contains("found no static test path"), "{baseline}");

    let unknown_only = Summary {
        no_static_path: 0,
        static_unknown: 2,
        ..no_path_summary()
    };
    let rendered = render(&python_note_output(unknown_only, python_tests(false)));
    assert!(
        rendered.contains("could not classify any of the 2 changed expression(s)"),
        "{rendered}"
    );
    assert!(!rendered.contains("Python test file"), "{rendered}");

    let no_rust = Summary {
        changed_rust_files: 0,
        ..no_path_summary()
    };
    let rendered = render(&python_note_output(no_rust, python_tests(false)));
    assert!(!rendered.contains("Python test file"), "{rendered}");

    // Only the added sentence differs from the baseline.
    let with = render(&python_note_output(no_path_summary(), python_tests(false)));
    let flat_with = with.split_whitespace().collect::<Vec<_>>().join(" ");
    let flat_base = baseline.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat_with.len() > flat_base.len());
    assert!(!flat_base.contains("Python"), "{baseline}");
}

#[test]
fn all_no_path_disclosure_for_bindings_does_not_presume_external_tests_exist() {
    let cross_language = || {
        let mut finding = unknown_finding();
        finding.static_limit_kind =
            Some(crate::domain::StaticLimitKind::CrossLanguageOracleVisibilityUnresolved);
        finding
    };
    let output_with = |findings: Vec<Finding>| CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            changed_rust_files: 1,
            probes: 2,
            findings: 2,
            no_static_path: 2,
            ..Summary::default()
        },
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
    };
    let flat = |output: &CheckOutput| {
        render(output)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };

    let bindings = flat(&output_with(vec![cross_language(), cross_language()]));
    assert!(
        bindings.contains(
            "if none does, add or check tests in the bindings' other language that observe the changed behavior."
        ),
        "got:\n{bindings}"
    );
    assert!(
        !bindings.contains("add co-located tests"),
        "got:\n{bindings}"
    );

    // A mixed diff names both repairs, so neither finding's own next
    // step is contradicted.
    let mixed = flat(&output_with(vec![cross_language(), unknown_finding()]));
    assert!(
        mixed.contains(
            "if none does, add co-located tests that observe the changed behavior, or, for a language binding, tests in the binding's other language."
        ),
        "got:\n{mixed}"
    );

    let plain = flat(&output_with(vec![unknown_finding(), unknown_finding()]));
    assert!(
        plain.contains("if none does, add co-located tests that observe the changed behavior."),
        "got:\n{plain}"
    );
}

#[test]
fn render_emits_all_no_path_disclosure_for_infection_unknown_findings() {
    // Also fires for infection_unknown / propagation_unknown / static_unknown classes.
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 1,
            findings: 1,
            static_unknown: 1,
            ..Summary::default()
        },
        findings: vec![unknown_finding()],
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

    let rendered = render(&output);

    let flat = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains(
            "ripr could not classify any of the 1 changed expression(s) in this diff well enough to establish a static test path"
        ) && !flat.contains("found no static test path"),
        "static_unknown must not read as a found absence of a path (#8389); got:\n{rendered}"
    );
}

#[test]
fn render_all_no_path_disclosure_counts_linked_related_tests() {
    let mut finding = unknown_finding();
    let related_test = RelatedTest {
        name: "test_handles_disabled".to_string(),
        file: PathBuf::from("tests/sample.rs"),
        line: 22,
        oracle: Some("assert_eq!(actual, expected)".to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    };
    finding.related_tests.push(related_test.clone());
    let mut duplicate_finding = unknown_finding();
    duplicate_finding.related_tests.push(related_test);
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 1,
            findings: 2,
            static_unknown: 2,
            ..Summary::default()
        },
        findings: vec![finding, duplicate_finding],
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

    let rendered = render(&output);

    let flat = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("analyzed: 2 changed expression(s) and 1 statically linked related"),
        "expected related-test count disclosure; got:\n{rendered}"
    );
}

#[test]
fn all_no_path_disclosure_counts_related_tests_before_packing() {
    // The finding line reads "Related test (1 of 81 matched rows)" from
    // the matched row total; the scope note must neither report only the
    // 8 retained rows nor call 81 related-test rows 81 tests (one test
    // can own many).
    let related = |line: usize| RelatedTest {
        name: format!("test_{line}"),
        file: PathBuf::from("tests/sample.rs"),
        line,
        oracle: None,
        oracle_kind: OracleKind::Unknown,
        oracle_strength: OracleStrength::None,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    };
    let packed = |lines: std::ops::Range<usize>, total: usize| {
        let mut finding = unknown_finding();
        finding.related_tests = lines.map(related).collect();
        finding.related_tests_matched_total = Some(total);
        finding
    };
    let output = |findings: Vec<Finding>| CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        unlinked_python_tests: None,
        outside_root_changes: None,
        owner_opt_outs: Vec::new(),
        untracked_working_tree_source_paths: Vec::new(),
        ignored_working_tree_source_paths: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: findings.len(),
            findings: findings.len(),
            static_unknown: findings.len(),
            ..Summary::default()
        },
        findings,
        preview_language_advisories: Vec::new(),
        language_runs: Vec::new(),
        no_scope_provided: false,
        unanalyzed_working_tree: false,
        suppression: None,
        analysis_outcome: None,
        partial_scope: None,
        file_fact_cache: None,
        dispatched_preview_languages: Vec::new(),

        analyzed_revisions: None,
    };

    // The note wraps at the terminal width; compare its words.
    let flat = |text: String| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let one = flat(render(&output(vec![packed(0..8, 81)])));
    assert!(
        one.contains(
            "analyzed: 1 changed expression(s) and at least 8 statically linked related test(s) across 81 matched related-test row(s)."
        ),
        "a single packed finding reports its matched total; got:\n{one}"
    );

    let two = flat(render(&output(vec![
        packed(0..8, 81),
        packed(100..108, 20),
    ])));
    assert!(
        two.contains(
            "and at least 16 statically linked related test(s) across at least 81 matched related-test row(s)."
        ),
        "packed totals across findings are a floor; got:\n{two}"
    );

    // Three findings retain 24 distinct rows while one hid 2 more: the
    // 24 rows are a floor, not an exact count.
    let floor = flat(render(&output(vec![
        packed(0..8, 10),
        packed(100..108, 8),
        packed(200..208, 8),
    ])));
    assert!(
        floor.contains(
            "and at least 24 statically linked related test(s) across at least 24 matched related-test row(s)."
        ),
        "retained rows are a floor once any finding is packed; got:\n{floor}"
    );

    let unpacked = flat(render(&output(vec![packed(0..8, 8), packed(100..108, 8)])));
    assert!(
        unpacked.contains("and 16 statically linked related test(s)."),
        "without packing the retained rows are exact; got:\n{unpacked}"
    );
}

#[test]
fn human_advisory_prose_wrap_preserves_words_and_fixed_width() {
    let prose = "ripr saw a test reaching public API that may call toward this change through a transitive path it does not fully trace (pub to pub(crate) helper chains, macros, or generics). This is not a coverage assessment -- ripr cannot confirm or deny that the change is observed.";
    let wrapped = super::wrap_human_prose(prose, "  - ", "    ");

    assert!(wrapped.lines().all(|line| line.chars().count() <= 100));
    assert_eq!(
        wrapped
            .trim_start_matches("  - ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
        prose
    );
}

#[test]
fn render_omits_all_no_path_disclosure_when_a_finding_reaches() {
    // Honesty (dogfood: anyhow Chain::len): an unknown-class finding can carry
    // reach=yes (a test DOES reach the change). Claiming "no static test path"
    // then contradicts the finding's own reach evidence, so the all-no-path
    // note must be suppressed when any finding reaches.
    let mut finding = unknown_finding();
    finding.ripr.reach.state = StageState::Yes;
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 1,
            findings: 1,
            static_unknown: 1,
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
    };

    let rendered = render(&output);

    assert!(
        !rendered.contains("ripr found no static test path for any"),
        "must not claim no-static-path when a finding reaches; got:\n{rendered}"
    );
}

#[test]
fn render_keeps_all_no_path_disclosure_for_callee_only_reach() {
    // #7003: a callee-only finding reports reach weak — no test reaches
    // the owner — so it must not suppress the all-no-path note the way
    // a `reach: yes` finding does.
    let mut finding = unknown_finding();
    finding.ripr.reach = stage(
        StageState::Weak,
        Confidence::Low,
        &format!("{CALLEE_ONLY_REACH_PREFIX}: observes_callee_outcome"),
    );
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 1,
            findings: 1,
            static_unknown: 1,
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
    };

    let rendered = render(&output);

    assert!(
        rendered.contains("ripr could not classify any of the 1 changed expression(s)"),
        "a callee-only (reach weak) finding must not suppress the all-no-path note; got:\n{rendered}"
    );
}

#[test]
fn render_omits_all_no_path_disclosure_when_exposed_finding_exists() {
    // If any finding is exposed, the per-finding output carries the signal.
    // Do NOT emit the all-no-path note.
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 2,
            findings: 2,
            exposed: 1,
            no_static_path: 1,
            ..Summary::default()
        },
        findings: vec![sample_finding(), unknown_finding()],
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

    let rendered = render(&output);

    assert!(
        !rendered.contains("ripr found no static test path for any of the"),
        "must NOT emit all-no-path disclosure when an exposed finding exists; got:\n{rendered}"
    );
}

#[test]
fn render_omits_all_no_path_disclosure_when_weakly_exposed_finding_exists() {
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 1,
            findings: 1,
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

    let rendered = render(&output);

    assert!(
        !rendered.contains("ripr found no static test path for any of the"),
        "must NOT emit all-no-path disclosure when a weakly_exposed finding exists; got:\n{rendered}"
    );
}

#[test]
fn render_omits_all_no_path_disclosure_when_zero_findings() {
    // Zero findings is a different case (handled by no-probes message).
    // The all-no-path disclosure must NOT fire here.
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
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
    };

    let rendered = render(&output);

    assert!(
        !rendered.contains("ripr found no static test path for any of the"),
        "must NOT emit all-no-path disclosure when there are zero findings; got:\n{rendered}"
    );
}

#[test]
fn render_all_no_path_disclosure_uses_finding_count_not_probe_count() {
    // The count shown must be the no-path/unknown total (= findings), not probes.
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 5,
            findings: 3,
            no_static_path: 2,
            static_unknown: 1,
            ..Summary::default()
        },
        findings: vec![unknown_finding(), unknown_finding(), unknown_finding()],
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

    let rendered = render(&output);

    assert!(
        rendered.contains("for any of the 3 changed expression(s)"),
        "expected count=3 (findings), not 5 (probes); got:\n{rendered}"
    );
}

#[test]
fn render_all_no_path_disclosure_uses_conservative_static_language() {
    // Verify the disclosure does not use forbidden mutation-testing vocabulary.
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.2".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary {
            probes: 1,
            findings: 1,
            no_static_path: 1,
            ..Summary::default()
        },
        findings: vec![unknown_finding()],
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

    let rendered = render(&output);

    assert!(!rendered.contains("killed"), "must not use 'killed'"); // ripr-allow: static-language: test guard verifying disclosure does not emit forbidden mutation-testing term
    assert!(!rendered.contains("survived"), "must not use 'survived'"); // ripr-allow: static-language: test guard verifying disclosure does not emit forbidden mutation-testing term
    assert!(!rendered.contains("untested"), "must not use 'untested'"); // ripr-allow: static-language: test guard verifying disclosure does not emit forbidden mutation-testing term
    assert!(!rendered.contains("proven"), "must not use 'proven'"); // ripr-allow: static-language: test guard verifying disclosure does not emit forbidden mutation-testing term
    assert!(!rendered.contains("adequate"), "must not use 'adequate'"); // ripr-allow: static-language: test guard verifying disclosure does not emit forbidden mutation-testing term
    assert!(
        rendered.contains("ripr found no static test path"),
        "expected absence-of-path statement"
    );
}

#[test]
fn preview_disclosure_counts_files_with_language_display_names() {
    let advisory = |language: &str, file_count: usize, enabled: bool| PreviewLanguageAdvisory {
        language: language.to_string(),
        file_count,
        sample_paths: Vec::new(),
        changed_paths: Vec::new(),
        javascript_file_count: 0,
        enabled,
        nested_packages: Vec::new(),
    };
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary::default(),
        findings: vec![],
        preview_language_advisories: vec![
            advisory("typescript", 1, true),
            advisory("python", 1, true),
            advisory("javascript", 2, true),
            advisory("typescript", 1, false),
        ],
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
        dispatched_preview_languages: vec![
            "typescript".to_string(),
            "python".to_string(),
            "javascript".to_string(),
        ],

        analyzed_revisions: None,
    };

    let rendered = render(&output);

    // The not-enabled TypeScript note names the adapter either way; its
    // wording depends on whether this binary can analyze TypeScript.
    let not_enabled = if cfg!(feature = "lang-typescript") {
        "Note: this diff contains 1 TypeScript file. The TypeScript adapter is preview"
    } else {
        "Note: this diff contains 1 TypeScript file. The TypeScript adapter is not compiled into this ripr binary"
    };
    for expected in [
        "Note: 1 TypeScript file analyzed under preview support",
        "Note: 1 Python file analyzed under preview support",
        "Note: 2 JavaScript files analyzed under preview support",
        not_enabled,
    ] {
        assert!(
            rendered.contains(expected),
            "expected `{expected}`; got:\n{rendered}"
        );
    }
    for forbidden in ["(s) analyzed", "Typescript", "Javascript", "Python(s)"] {
        assert!(
            !rendered.contains(forbidden),
            "must not render `{forbidden}`; got:\n{rendered}"
        );
    }
}

/// #4555: the TypeScript adapter also analyzes JavaScript, so a
/// JavaScript-only advisory says "JavaScript file", a mixed one says
/// "TypeScript/JavaScript files", and the not-enabled note keeps the
/// `"typescript"` config value with a gloss that it covers JavaScript.
#[test]
fn typescript_advisory_names_javascript_and_mixed_files() {
    let advisory =
        |file_count: usize, javascript_file_count: usize, enabled: bool| PreviewLanguageAdvisory {
            language: "typescript".to_string(),
            file_count,
            sample_paths: Vec::new(),
            changed_paths: Vec::new(),
            javascript_file_count,
            enabled,
            nested_packages: Vec::new(),
        };
    let render_one = |advisory: PreviewLanguageAdvisory, completed: &[&str]| {
        render(&CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.1".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("repo"),
            base: None,
            summary: Summary::default(),
            findings: vec![],
            preview_language_advisories: vec![advisory],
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
            dispatched_preview_languages: completed.iter().map(ToString::to_string).collect(),

            analyzed_revisions: None,
        })
    };

    let javascript_only = render_one(advisory(1, 1, true), &["javascript"]);
    assert!(
        javascript_only.contains("Note: 1 JavaScript file analyzed under preview support"),
        "{javascript_only}"
    );
    let mixed = render_one(advisory(3, 1, true), &["typescript", "javascript"]);
    assert!(
        mixed.contains("Note: 3 TypeScript/JavaScript files analyzed under preview support"),
        "{mixed}"
    );
    let typescript_only = render_one(advisory(2, 0, true), &["typescript"]);
    assert!(
        typescript_only.contains("Note: 2 TypeScript files analyzed under preview support"),
        "{typescript_only}"
    );

    let not_enabled = render_one(advisory(1, 1, false), &[]);
    let expected = if cfg!(feature = "lang-typescript") {
        "Note: this diff contains 1 JavaScript file. The TypeScript/JavaScript adapter is preview"
    } else {
        "Note: this diff contains 1 JavaScript file. The TypeScript/JavaScript adapter is not compiled into this ripr binary"
    };
    assert!(not_enabled.contains(expected), "{not_enabled}");
    if cfg!(feature = "lang-typescript") {
        assert!(
            not_enabled.contains("enabled = [\"typescript\"]")
                && !not_enabled.contains(r#""rust""#),
            "a non-Rust root must suggest typescript only: {not_enabled}"
        );
        assert!(
            not_enabled.contains("(\"typescript\" enables the adapter for JavaScript files too.)"),
            "{not_enabled}"
        );
    }
    // A TypeScript-only diff counts TypeScript files and gets no
    // JavaScript gloss. The adapter name itself says
    // "TypeScript/JavaScript" in every build.
    let typescript_not_enabled = render_one(advisory(1, 0, false), &[]);
    assert!(
        typescript_not_enabled.contains("Note: this diff contains 1 TypeScript file."),
        "{typescript_not_enabled}"
    );
    for forbidden in ["JavaScript file.", "enables the adapter for JavaScript"] {
        assert!(
            !typescript_not_enabled.contains(forbidden),
            "TypeScript-only note must not render `{forbidden}`:\n{typescript_not_enabled}"
        );
    }
}

/// #5510, #15347: the human digest names the selected related test with its
/// shared sentence. A Perl miss is evidence only, so the unconfirmed direct row
/// stays selected over the oracle-free advisory row in either order, and the
/// advisory row never borrows its reason.
#[cfg(feature = "lang-perl")]
#[test]
fn perl_packet_backed_digest_reason_follows_the_named_row() -> Result<(), String> {
    use crate::output::related_test_miss::related_test_miss_reason;
    let finding = crate::analysis::perl_direct_and_advisory_finding()?;
    let [direct, advisory] = finding.related_tests.as_slice() else {
        return Err(format!("expected two rows: {:?}", finding.related_tests));
    };
    let why = related_test_miss_reason(direct, &finding.probe.family)
        .ok_or("the direct row should have a reason")?;
    assert_eq!(
        related_test_miss_reason(advisory, &finding.probe.family),
        None
    );
    let config = crate::config::RiprConfig::default();
    let digest =
        super::sections::render_finding_digest_with_config(&finding, &config, Path::new("."), &[]);
    assert!(
        digest.contains(&format!(" {} ({why})\n", direct.name)),
        "{digest}"
    );
    let mut advisory_first = finding.clone();
    advisory_first.related_tests.reverse();
    let digest = super::sections::render_finding_digest_with_config(
        &advisory_first,
        &config,
        Path::new("."),
        &[],
    );
    assert!(
        digest.contains(&format!(" {} ({why})\n", direct.name)),
        "{digest}"
    );
    assert!(
        !digest.contains(&format!(" {}\n", advisory.name)),
        "{digest}"
    );
    Ok(())
}

/// #5496, #15347: the digest uses only the selected row's miss. Reordering
/// the weak sibling must not transfer its explanation to the mock row.
#[cfg(feature = "lang-python")]
#[test]
fn python_production_digest_reason_follows_the_named_row() -> Result<(), String> {
    use crate::output::related_test_miss::related_test_miss_reason;
    let finding = crate::analysis::python_direct_and_advisory_finding()?;
    let explained = finding
        .related_tests
        .iter()
        .find(|row| row.miss.is_some())
        .ok_or("expected one explained row")?;
    let withheld = finding
        .related_tests
        .iter()
        .find(|row| row.miss.is_none())
        .ok_or("expected one withheld row")?;
    let why = related_test_miss_reason(explained, &finding.probe.family)
        .ok_or("the explained row should have a reason")?;
    assert_eq!(
        related_test_miss_reason(withheld, &finding.probe.family),
        None
    );
    let config = crate::config::RiprConfig::default();
    let digest =
        super::sections::render_finding_digest_with_config(&finding, &config, Path::new("."), &[]);
    assert!(
        digest.contains(&format!(" {}\n", withheld.name)),
        "{digest}"
    );
    assert!(!digest.contains(&why), "{digest}");
    let mut reordered = finding.clone();
    reordered
        .related_tests
        .sort_by_key(|row| row.name != explained.name);
    let reordered_digest = super::sections::render_finding_digest_with_config(
        &reordered,
        &config,
        Path::new("."),
        &[],
    );
    assert!(
        reordered_digest.contains(&format!(" {}\n", withheld.name)),
        "{reordered_digest}"
    );
    assert!(!reordered_digest.contains(&why), "{reordered_digest}");

    // When the weak row alone is selected, its actual reason must survive.
    reordered
        .related_tests
        .retain(|row| row.name == explained.name);
    let single_digest = super::sections::render_finding_digest_with_config(
        &reordered,
        &config,
        Path::new("."),
        &[],
    );
    assert!(
        single_digest.contains(&format!(" {} ({why})\n", explained.name)),
        "{single_digest}"
    );
    Ok(())
}

// Replay 2026-12-05: a `no_static_path` finding whose producer names a test
// entry it could not trace to the change (RIPR-SPEC-0114) must not say that
// no test reaches the change, in its Why line or in the Summary count. The
// same class without the reach stop reason keeps both plain readings.
#[test]
fn untraced_reach_no_path_finding_does_not_claim_no_test_reaches_it() {
    let render_with = |finding: &Finding| {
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
                findings: 1,
                no_static_path: 1,
                ..Summary::default()
            },
            findings: vec![finding.clone()],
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
        render(&output)
    };
    let mut finding = sample_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.ripr.reach = stage(
        StageState::No,
        Confidence::Medium,
        "No static test path found for the changed owner",
    );
    finding.stop_reasons = vec![crate::domain::StopReason::TransitiveReachUnresolved];
    finding.static_limit_kind =
        Some(crate::domain::StaticLimitKind::RustIntegrationPublicApiPathUnresolved);
    let untraced = render_with(&finding);
    assert!(
        untraced.contains("1 no test path (1 through a call path ripr could not trace)"),
        "{untraced}"
    );
    assert!(
        untraced.contains(&format!(
            "Why no path: {}",
            super::sections::UNTRACED_REACH_NO_PATH_HINT
        )),
        "{untraced}"
    );
    assert!(
        !untraced.contains("no related test was found that reaches this change"),
        "{untraced}"
    );
    // Control: without the producer's reach stop reason the plain reading
    // stands.
    finding.stop_reasons.clear();
    finding.static_limit_kind = None;
    let plain = render_with(&finding);
    assert!(plain.contains(": 1 no test path\n"), "{plain}");
    assert!(!plain.contains("could not trace"), "{plain}");
    assert!(
        plain.contains("Why no path: no related test was found that reaches this change"),
        "{plain}"
    );
}

/// #17440: an explicit `--base` whose range is empty puts the untracked
/// repair under Start here, once, and leaves the header line as a plain
/// disclosure (the `no_scope_provided` case is covered above).
#[test]
fn explicit_empty_range_puts_the_untracked_repair_under_start_here_once() -> Result<(), String> {
    let mut output = empty_range_output(
        Some("main"),
        crate::analysis_outcome::AnalysisOutcomeKind::NoScope,
        0,
    )?;
    output.unanalyzed_working_tree = true;
    output.untracked_working_tree_source_paths = vec!["src/new.rs".to_string()];
    let rendered = render(&output);
    assert!(
        rendered.contains("untracked: 1 file not analyzed (src/new.rs)\n"),
        "the header must not carry the repair here:\n{rendered}"
    );
    assert!(
        rendered.contains(
            "Safe next action: run `git add -N <paths>` for the new files, then `ripr check --worktree`"
        ),
        "{rendered}"
    );
    assert_eq!(
        rendered.matches("git add -N <paths>").count(),
        1,
        "{rendered}"
    );
    Ok(())
}

/// #18905: a reach-family static limitation carries the route-specific
/// `Next:`, so the generic `transitive_reach_unresolved` line is not printed
/// above it. A limitation of another family, and no limitation at all, keep
/// the generic line.
#[test]
fn reach_limitation_replaces_the_generic_reach_next_step() {
    use crate::domain::{StaticLimitKind, StopReason};
    let generic = format!(
        "    Next: {}\n",
        StopReason::TransitiveReachUnresolved.next_step()
    );
    let mut finding = sample_finding();
    finding.class = ExposureClass::NoStaticPath;
    finding.stop_reasons = vec![StopReason::TransitiveReachUnresolved];
    for kind in [
        StaticLimitKind::PythonTransitiveReachUnresolved,
        StaticLimitKind::RustTransitiveReachUnresolved,
        StaticLimitKind::RustIntegrationPublicApiPathUnresolved,
    ] {
        finding.static_limit_kind = Some(kind);
        let rendered = render_finding(&finding);
        assert!(
            rendered.contains("(transitive_reach_unresolved)\n"),
            "{rendered}"
        );
        assert!(!rendered.contains(&generic), "{kind:?}: {rendered}");
    }
    finding.static_limit_kind = Some(StaticLimitKind::MissingImportGraph);
    let other = render_finding(&finding);
    assert!(other.contains(&generic), "{other}");
    finding.static_limit_kind = None;
    let plain = render_finding(&finding);
    assert!(plain.contains(&generic), "{plain}");
}

#[test]
fn line_break_in_a_test_title_stays_inside_its_human_row() {
    let mut finding = typescript_preview_finding(false);
    let test = crate::domain::RelatedTest {
        name: "t\nZZMARK=1".to_string(),
        file: PathBuf::from("tests/a\nZZMARK=2.test.ts"),
        line: 3,
        oracle: Some("expect(limit(20)).toBeGreaterThan(0)".to_string()),
        oracle_kind: crate::domain::OracleKind::RelationalCheck,
        oracle_strength: crate::domain::OracleStrength::Weak,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        role: Default::default(),
        miss_support: None,
    };
    finding.related_tests = vec![test];
    let digest = render(&single_finding_output(finding.clone()));
    let full = render_finding(&finding);
    for report in [digest, full] {
        assert!(report.contains("t\\nZZMARK=1"), "{report}");
        assert!(
            !report
                .lines()
                .any(|line| line.trim_start().starts_with("ZZMARK")),
            "{report}"
        );
    }
}

/// A title is spelled where it is printed, so it cannot change another row:
/// each report has the rows it has for an ordinary title.
#[test]
fn line_break_in_a_test_title_leaves_every_other_row_unchanged() {
    let reports = |title: &str| {
        let mut finding = typescript_preview_finding(false);
        finding.related_tests = vec![crate::domain::RelatedTest {
            name: title.to_string(),
            file: PathBuf::from("tests/pricing.test.ts"),
            line: 3,
            oracle: Some("expect(limit(20)).toBeGreaterThan(0)".to_string()),
            oracle_kind: crate::domain::OracleKind::RelationalCheck,
            oracle_strength: crate::domain::OracleStrength::Weak,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            role: Default::default(),
            miss_support: None,
        }];
        let output = single_finding_output(finding.clone());
        [
            render(&output),
            render_full_with_config(&output, &RiprConfig::default()),
            render_finding(&finding),
        ]
    };
    let plain = reports("plain");
    for title in [
        "\n  -",
        "\n  ",
        ":\n  ",
        "\nNext",
        "x\r\n  Why",
        "\n\nStart here:",
    ] {
        let spelled = title.replace('\r', "\\r").replace('\n', "\\n");
        for (report, expected) in reports(title).iter().zip(&plain) {
            assert_eq!(
                report.replace(&spelled, "plain"),
                *expected,
                "{title:?} changed more than its own text"
            );
        }
    }
}
