#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{render, render_with_config_anchored};
use crate::app::{CheckOutput, Mode};
use crate::config::RiprConfig;
use crate::domain::{
    Confidence, DeltaKind, DiscriminatorShape, ExposureClass, Finding, FindingCanonicalGap,
    LanguageId, LanguageStatus, MissingDiscriminatorFact, OracleKind, OracleStrength, Probe,
    ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence, SourceLocation, StageEvidence,
    StageState, StaticLimitKind, StopReason, Summary, SymbolId,
};
use crate::output::path::CheckoutAnchor;
use std::path::PathBuf;

#[test]
fn refusal_renders_one_workflow_command_error_with_identity_and_route() {
    // #7332: the GitHub-format stream stays parseable workflow commands —
    // one error annotation whose escaped data carries the typed identity
    // and repair route, never zero bytes.
    let notice =
        crate::core_error::CoreError::repository_root_unusable("not inside a Git work tree")
            .refusal_notice(&crate::config::config_error_summary);
    let rendered = super::render_refusal(&notice);
    assert!(
        rendered.starts_with("::error title=ripr refusal::"),
        "unexpected refusal line: {rendered}"
    );
    assert!(rendered.ends_with('\n'), "refusal line must end newline");
    assert_eq!(rendered.lines().count(), 1, "exactly one annotation");
    let expected = format!(
        "run refused: run_status={}; repair_route={}; {}",
        notice.identity, notice.repair_route, notice.message
    );
    assert!(
        rendered.contains(&expected),
        "escaped data must carry identity, route, and diagnostic: {rendered}"
    );
}

#[test]
fn render_reports_empty_findings_as_notice() {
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

        analyzed_revisions: None,
    };

    let rendered = render(&output);

    assert_eq!(
        rendered,
        "::notice title=ripr::No static exposure findings found\n"
    );
}

/// #13658: a diff with no analyzable source (docs-only) examined nothing,
/// so the stream must warn instead of printing the clean notice. The
/// negative control is a diff that changed an analyzable Rust file and
/// found nothing.
#[test]
fn render_never_calls_a_no_analyzable_source_run_clean() -> Result<(), String> {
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
    // A docs-only diff changed files but none ripr analyzes: also nothing
    // examined, matching the human "Nothing to check" state.
    let mut docs_only = output_with_unknown_finding();
    docs_only.findings.clear();
    docs_only.analysis_outcome = Some(outcome(AnalysisOutcomeKind::NoBehavioralCandidates, 1)?);
    assert_eq!(docs_only.summary.changed_rust_files, 0);
    let rendered = render(&docs_only);
    assert!(
        rendered.starts_with("::warning title=ripr nothing analyzed::"),
        "{rendered}"
    );

    let mut healthy = output_with_unknown_finding();
    healthy.findings.clear();
    healthy.summary.changed_rust_files = 1;
    healthy.analysis_outcome = Some(outcome(AnalysisOutcomeKind::NoBehavioralCandidates, 1)?);
    assert_eq!(
        render(&healthy),
        "::notice title=ripr::No static exposure findings found\n"
    );
    Ok(())
}

fn revisions(working_tree: bool) -> crate::analysis::AnalyzedRevisions {
    crate::analysis::AnalyzedRevisions {
        base_ref: "origin/main".to_string(),
        base_commit: Some("1a2b3c4d5e6f".to_string()),
        merge_base_commit: Some("9f8e7d6c5b4a".to_string()),
        loaded_diff_origin: None,
        head_commit: Some("5d6e7f8a9b0c".to_string()),
        working_tree,
        ..Default::default()
    }
}

/// RIPR-SPEC-0116 amendment: a live-repository run leads the stream with
/// one notice naming the analyzed base and head, so a PR check says
/// whether it read committed history or the working tree.
#[test]
fn render_leads_with_analyzed_base_and_head_notice() {
    let mut output = output_with_unknown_finding();
    output.analyzed_revisions = Some(revisions(true));
    let rendered = render(&output);
    assert!(
        rendered.starts_with(
            "::notice title=ripr analyzed::base origin/main 1a2b3c4 (diff from merge base 9f8e7d6); head working tree (HEAD 5d6e7f8 plus any uncommitted changes)\n"
        ),
        "{rendered}"
    );
    output.analyzed_revisions = Some(revisions(false));
    let committed = render(&output);
    assert!(
        committed.starts_with(
            "::notice title=ripr analyzed::base origin/main 1a2b3c4 (diff from merge base 9f8e7d6); head HEAD 5d6e7f8\n"
        ),
        "{committed}"
    );
    output.analyzed_revisions = None;
    assert!(!render(&output).contains("title=ripr analyzed::"));
}

/// RIPR-SPEC-0116: a working-tree read names untracked routed files its
/// diff cannot contain, and its empty-range warning describes the
/// working-tree diff instead of `<base>...HEAD`.
#[test]
fn working_tree_read_warns_on_untracked_files_and_describes_its_range() {
    let mut output = output_with_unknown_finding();
    output.findings.clear();
    output.base = Some("origin/main".to_string());
    output.no_scope_provided = true;
    output.untracked_working_tree_source_paths = vec!["src/new.rs".to_string()];
    output.analyzed_revisions = Some(revisions(true));
    let rendered = render(&output);
    assert!(
        rendered.contains(
            "::warning title=ripr untracked files not analyzed::Untracked files (src/new.rs) are not in the working-tree diff"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "::warning title=ripr no analysis scope::The working tree has no analyzable changed files against `origin/main`"
        ),
        "{rendered}"
    );
    assert!(!rendered.contains("origin/main...HEAD"), "{rendered}");
    output.analyzed_revisions = Some(revisions(false));
    let committed = render(&output);
    assert!(
        !committed.contains("untracked files not analyzed"),
        "{committed}"
    );
    assert!(
        committed.contains("`origin/main...HEAD` has no analyzable changed files"),
        "{committed}"
    );
}

/// #20437: a working-tree read that related a test from an untracked file
/// says the test was read and counts, and keeps the "not analyzed" warning
/// for the untracked files it did not read.
#[test]
fn working_tree_read_names_untracked_test_files_it_related() {
    let mut output = output_with_unknown_finding();
    output.base = Some("origin/main".to_string());
    output.findings[0]
        .related_tests
        .push(crate::domain::RelatedTest {
            name: "big".to_string(),
            file: PathBuf::from("tests/new.rs"),
            line: 3,
            oracle: None,
            oracle_kind: crate::domain::OracleKind::Unknown,
            oracle_strength: crate::domain::OracleStrength::Weak,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        });
    output.untracked_working_tree_source_paths =
        vec!["tests/new.rs".to_string(), "src/extra.rs".to_string()];
    output.analyzed_revisions = Some(revisions(true));
    let rendered = render(&output);
    assert!(
        rendered.contains(
            "::warning title=ripr untracked tests read::Tests in untracked files (tests/new.rs) were read and may count toward these results, but Git does not hold them: run `git add <path>` before you commit"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "::warning title=ripr untracked files not analyzed::Untracked files (src/extra.rs) are not in the working-tree diff"
        ),
        "{rendered}"
    );
    // A kept test that asserts nothing about the change was read, and only
    // "may count" is true of it.
    let new_test = output.findings[0].related_tests.len() - 1;
    output.findings[0].related_tests[new_test].miss =
        Some(crate::domain::RelatedTestMiss::AssertionNotObserving);
    let hedged = render(&output);
    assert!(
        hedged.contains("(tests/new.rs) were read and may count toward these results"),
        "{hedged}"
    );
    // More related tests matched than were kept: the other files are not
    // called unread.
    output.findings[0].related_tests_matched_total = Some(12);
    let capped = render(&output);
    assert!(
        capped.contains(
            "::warning title=ripr untracked files not analyzed as changed code::Untracked files (src/extra.rs)"
        ) && capped.contains(
            "Note that a test there may still count toward these results, because not every related test is kept."
        ),
        "{capped}"
    );
    output.findings[0].related_tests_matched_total = None;

    // Control: with no related test in it, the file is only "not analyzed".
    output.findings[0].related_tests.clear();
    let plain = render(&output);
    assert!(!plain.contains("untracked tests read"), "{plain}");
    assert!(
        plain.contains(
            "Untracked files (tests/new.rs, src/extra.rs) are not in the working-tree diff"
        ),
        "{plain}"
    );
}

fn partial_outcome() -> Result<crate::analysis_outcome::AnalysisOutcome, String> {
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
        AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    AnalysisOutcome::new(
        AnalysisOutcomeKind::PartialWithLimitations,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 2,
            ..AnalysisOutcomeCounts::default()
        },
        vec![AnalysisLimitation::new(
            AnalysisLimitationKind::LanguageScopeUnsupported,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::InspectFailure,
                "Not analyzed (Go: 1): pkg/calc.go.",
            )?,
        )],
    )
}

#[test]
fn render_never_calls_an_incomplete_analysis_clean() -> Result<(), String> {
    // A Perl- or Go-only diff is `partial_with_limitations`; the GitHub
    // stream printed only "No static exposure findings found".
    let mut output = output_with_unknown_finding();
    output.findings.clear();
    output.analysis_outcome = Some(partial_outcome()?);

    let rendered = render(&output);

    assert!(
        !rendered.contains("No static exposure findings found"),
        "{rendered}"
    );
    assert!(
        rendered.starts_with(
            "::warning title=ripr analysis incomplete::Analysis outcome: partial_with_limitations"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains("Zero findings is not a clean result"),
        "{rendered}"
    );
    assert!(
        rendered
            .contains("Limitation: language_scope_unsupported: Not analyzed (Go: 1): pkg/calc.go."),
        "{rendered}"
    );
    Ok(())
}

/// #10520: a complete outcome can carry advisory limitations (EolOnlyChurn,
/// #4952). Human, JSON, and SARIF disclose them; the GitHub stream must
/// not be the one surface that stays silent — but as a notice, since the
/// limitation is advisory and the scope was fully analyzed.
#[test]
fn render_discloses_complete_outcome_advisory_limitations() -> Result<(), String> {
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
        AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let outcome = AnalysisOutcome::new(
        AnalysisOutcomeKind::CompleteWithFindings,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 2,
            finding_count: 1,
            ..AnalysisOutcomeCounts::default()
        },
        vec![AnalysisLimitation::new(
            AnalysisLimitationKind::EolOnlyChurn,
            AnalysisStage::DiffLoad,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::Retry,
                "Re-run the analysis with the complete diff stream.",
            )?,
        )],
    )?;
    let mut output = output_with_unknown_finding();
    output.analysis_outcome = Some(outcome);

    let rendered = render(&output);

    assert!(
        rendered.contains("::notice title=ripr analysis limitations::"),
        "{rendered}"
    );
    assert!(rendered.contains("eol_only_churn"), "{rendered}");
    // Advisory, not scope-reducing: the incomplete warning must not fire.
    assert!(
        !rendered.contains("title=ripr analysis incomplete"),
        "{rendered}"
    );
    Ok(())
}

/// #13658: a `no_scope` outcome (empty/unparseable --diff) must not emit
/// the "No static exposure findings" notice.
#[test]
fn render_no_scope_outcome_is_a_warning_not_a_clean_notice() -> Result<(), String> {
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisOutcome, AnalysisOutcomeCounts, AnalysisOutcomeKind,
    };
    let outcome = AnalysisOutcome::new(
        AnalysisOutcomeKind::NoScope,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts::default(),
        Vec::new(),
    )?;
    let mut output = output_with_unknown_finding();
    output.findings = Vec::new();
    output.analysis_outcome = Some(outcome);
    let rendered = render(&output);
    assert!(
        !rendered.contains("No static exposure findings"),
        "{rendered}"
    );
    assert!(
        rendered.contains("::warning title=ripr nothing analyzed"),
        "{rendered}"
    );
    Ok(())
}

/// #10534 review follow-up: an EOL-only run with no findings still emits
/// the limitation notice — the empty complete branch must not silently
/// drop the advisory either.
#[test]
fn render_discloses_empty_complete_outcome_advisory_limitations() -> Result<(), String> {
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
        AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let outcome = AnalysisOutcome::new(
        AnalysisOutcomeKind::CompleteNoFindings,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 2,
            candidate_line_count: 2,
            finding_count: 0,
            ..AnalysisOutcomeCounts::default()
        },
        vec![AnalysisLimitation::new(
            AnalysisLimitationKind::EolOnlyChurn,
            AnalysisStage::DiffLoad,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::Retry,
                "Re-run the analysis with the complete diff stream.",
            )?,
        )],
    )?;
    let mut output = output_with_unknown_finding();
    output.findings = Vec::new();
    output.analysis_outcome = Some(outcome);

    let rendered = render(&output);

    assert!(
        rendered.contains("::notice title=ripr analysis limitations::"),
        "{rendered}"
    );
    assert!(rendered.contains("eol_only_churn"), "{rendered}");
    // Advisory, not scope-reducing: the incomplete warning must not fire.
    assert!(
        !rendered.contains("title=ripr analysis incomplete"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn render_scopes_findings_of_an_incomplete_analysis() -> Result<(), String> {
    let mut output = output_with_unknown_finding();
    output.analysis_outcome = Some(partial_outcome()?);

    let rendered = render(&output);

    let first = rendered.lines().next().unwrap_or_default();
    assert!(
        first.contains("findings cover only the analyzed scope"),
        "{rendered}"
    );
    assert!(
        rendered
            .contains("title=Static analysis could not judge this change (ripr static_unknown)::"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn render_escapes_annotations_and_includes_effective_stop_reason_for_unknowns() {
    let rendered = render(&output_with_unknown_finding());

    assert!(rendered.contains("::notice file=src/lib.rs,line=13,title=Static analysis could not judge this change (ripr static_unknown)::"));
    // Message (data) encoding: comma/colon stay literal, percent/CR/LF
    // escaped. The previous assertions pinned %3A/%2C in the message,
    // which the workflow-command parser does not decode in data —
    // visible scars (#4065).
    assert!(rendered.contains("Add: case, with 100%25 coverage%0Athen verify%0Doutcome"));
    assert!(rendered.contains("Stop reason: static_probe_unknown"));
    // #17342: the next step and the stop reason are separate sentences.
    assert!(
        rendered.contains("outcome. Stop reason: static_probe_unknown"),
        "{rendered}"
    );
}

/// #17342: a labelled segment starts a new sentence, and a segment that
/// already ends one gains no second period.
#[test]
fn end_sentence_closes_only_an_open_sentence() {
    for (before, after) in [
        (
            "Static RIPR exposure finding",
            "Static RIPR exposure finding.",
        ),
        ("Stop reason: a, b", "Stop reason: a, b."),
        ("Add a test.", "Add a test."),
        ("Is it?", "Is it?"),
        ("", ""),
    ] {
        let mut message = before.to_string();
        super::end_sentence(&mut message);
        assert_eq!(message, after);
    }
}

/// Property section of a workflow-command line (`file=...,title=...`),
/// excluding the message so a message containing `line=` cannot pass.
fn annotation_properties(command: &str) -> &str {
    let rest = command.strip_prefix("::").unwrap_or(command);
    let Some((level_and_props, _)) = rest.split_once("::") else {
        return "";
    };
    level_and_props
        .split_once(' ')
        .map(|(_, props)| props)
        .unwrap_or("")
}

fn finding_annotation_commands(rendered: &str) -> Vec<&str> {
    rendered
        .lines()
        .filter(|line| {
            line.starts_with("::notice file=")
                || line.starts_with("::warning file=")
                || line.starts_with("::error file=")
        })
        .collect()
}

#[test]
fn github_annotations_omit_line_property_for_line_zero_probe() {
    let mut output = output_with_unknown_finding();
    output.findings[0].probe.location.line = 0;

    let rendered = render(&output);
    let commands = finding_annotation_commands(&rendered);
    assert_eq!(
        commands.len(),
        1,
        "expected one finding annotation: {rendered}"
    );
    let properties = annotation_properties(commands[0]);
    assert!(
        commands[0].starts_with("::notice file=src/lib.rs,title=Static analysis could not judge this change (ripr static_unknown)::"),
        "line-0 probe must omit `,line=` from the command: {rendered}"
    );
    assert!(
        !properties.contains("line="),
        "line-0 command properties must not contain `line=` (neither `line=0` nor `,line=1`): {rendered}"
    );
    assert_eq!(
        properties,
        "file=src/lib.rs,title=Static analysis could not judge this change (ripr static_unknown)",
        "file and title stay; line is absent: {rendered}"
    );
}

#[test]
fn github_annotations_include_line_property_for_located_probe() {
    let rendered = render(&output_with_unknown_finding());
    let commands = finding_annotation_commands(&rendered);
    assert_eq!(commands.len(), 1, "{rendered}");
    assert!(
        commands[0].starts_with("::notice file=src/lib.rs,line=13,title=Static analysis could not judge this change (ripr static_unknown)::"),
        "located probe must keep `,line=13`: {rendered}"
    );
    assert!(
        annotation_properties(commands[0]).contains(",line=13,"),
        "{rendered}"
    );
}

#[test]
fn github_annotations_keep_line_one_as_located() {
    let mut output = output_with_unknown_finding();
    output.findings[0].probe.location.line = 1;

    let rendered = render(&output);
    let commands = finding_annotation_commands(&rendered);
    assert_eq!(commands.len(), 1, "{rendered}");
    assert!(
        annotation_properties(commands[0]).contains(",line=1,"),
        "line 1 is in-contract and must not be omitted as if it were 0: {rendered}"
    );
}

#[test]
fn github_annotations_omit_line_only_for_the_zero_probe_in_a_mixed_stream() {
    let mut output = output_with_unknown_finding();
    let mut unlocated = output.findings[0].clone();
    unlocated.id = "probe:src_lib_rs:0:static_unknown".to_string();
    unlocated.probe.id = ProbeId(unlocated.id.clone());
    unlocated.probe.location.line = 0;
    output.findings.push(unlocated);

    let rendered = render(&output);
    let commands = finding_annotation_commands(&rendered);
    assert_eq!(commands.len(), 2, "{rendered}");
    assert!(
        annotation_properties(commands[0]).contains(",line=13,"),
        "located finding stays located: {rendered}"
    );
    assert!(
        !annotation_properties(commands[1]).contains("line="),
        "unlocated finding omits `line=` from the command: {rendered}"
    );
}

#[test]
fn render_message_keeps_data_punctuation_literal() {
    // GitHub's workflow-command parser decodes data (the message) with
    // percent/CR/LF only: comma and colon arrive literally. Encoding
    // them as %2C/%3A leaves visible percent-escapes in the rendered
    // annotation (#4065).
    let mut output = output_with_unknown_finding();
    output.findings[0].recommended_next_step = Some(
        "Check Result::Err from assert_eq!(actual, expected) at 100% — naïve ünïcode".to_string(),
    );

    let rendered = render(&output);

    assert!(
        rendered.contains("Check Result::Err from assert_eq!(actual, expected) at 100%25"),
        "message punctuation must stay literal with only percent escaped: {rendered}"
    );
    assert!(
        rendered.contains("naïve ünïcode"),
        "unicode message bytes must pass through unescaped: {rendered}"
    );
    assert!(
        !rendered.contains("%2C") && !rendered.contains("%3A"),
        "old data encoding must fail: {rendered}"
    );
    assert_eq!(
        rendered.lines().count(),
        1,
        "one annotation must stay one physical line: {rendered}"
    );
}

#[test]
fn render_file_property_escapes_comma_colon_percent() {
    // Properties (file, title) decode comma/colon/percent in addition
    // to CR/LF: an unescaped comma splits the filename into metadata
    // (#4065). Unicode passes through raw — the escape map has no
    // UTF-8 branch.
    let mut output = output_with_unknown_finding();
    output.findings[0].probe.location.file = PathBuf::from("src/a,b:c%dé.rs");

    let rendered = render(&output);

    assert!(
        rendered.contains("file=src/a%2Cb%3Ac%25dé.rs,line=13"),
        "file property must escape comma/colon/percent, keep unicode literal: {rendered}"
    );
}

#[cfg(unix)]
#[test]
fn render_omits_file_placement_for_non_utf8_paths() {
    use std::os::unix::ffi::OsStrExt;
    let mut output = output_with_unknown_finding();
    output.findings[0].probe.location.file =
        PathBuf::from(std::ffi::OsStr::from_bytes(b"src/a_\xFF.rs"));

    let rendered = render(&output);

    assert!(
        !rendered.contains("file=") && !rendered.contains("line=13"),
        "a non-UTF-8 path must not claim a placement: {rendered}"
    );
    assert!(
        rendered.contains(
            "Location (file name is not valid UTF-8, so not placed): src/a_%25FF.rs:13. "
        ),
        "the %XX location must lead the message: {rendered}"
    );
}

#[cfg(unix)]
#[test]
fn render_keeps_literal_percent_distinct_from_non_utf8_marker() {
    use std::os::unix::ffi::OsStrExt;
    let mut output = output_with_unknown_finding();
    output.findings[0].probe.location.file =
        PathBuf::from(std::ffi::OsStr::from_bytes(b"a%FF_\xFF.rs"));

    let rendered = render(&output);

    // Wire `%2525FF_%25FF` decodes to `%25FF_%FF`: literal `%` stays `%25`.
    assert!(
        rendered.contains("not placed): a%2525FF_%25FF.rs:13. "),
        "literal percent and byte marker must differ: {rendered}"
    );
}

#[test]
fn render_keeps_placement_for_literal_percent_hex_paths() {
    let mut output = output_with_unknown_finding();
    output.findings[0].probe.location.file = PathBuf::from("src/a%FF.rs");

    let rendered = render(&output);

    assert!(
        rendered.contains("file=src/a%25FF.rs,line=13"),
        "a literal %FF name stays placeable: {rendered}"
    );
}

#[test]
fn render_omits_file_placement_for_control_character_paths() {
    // #6309: GitHub decodes only %25 %0D %0A %3A %2C in property values,
    // so a path with ESC/bidi cannot be named in `file=`. The annotation
    // drops placement and names the escaped location in its message.
    let mut output = output_with_unknown_finding();
    output.findings[0].probe.location.file = PathBuf::from("src/a\u{1b}[2J\u{202e}b.rs");

    let rendered = render(&output);

    assert!(
        !rendered.contains("file=") && !rendered.contains("line=13"),
        "an unplaceable path must not claim a placement: {rendered}"
    );
    assert!(
        rendered.contains("title=Static analysis could not judge this change (ripr static_unknown)::Location (file name has control characters, so not placed): src/a\\u{1b}[2J\\u{202e}b.rs:13. "),
        "the escaped location must lead the message: {rendered}"
    );
    assert!(
        !rendered.contains('\u{1b}') && !rendered.contains('\u{202e}'),
        "raw control text must not survive: {rendered:?}"
    );
}

#[test]
fn render_unplaced_location_shows_a_literal_percent_once() {
    // Stable path text encodes `%` as `%25` and `escape_data` encodes it
    // again; the message must still read as the original name.
    let mut output = output_with_unknown_finding();
    output.findings[0].probe.location.file = PathBuf::from("src/100%\u{1b}.rs");

    let rendered = render(&output);

    assert!(
        rendered.contains("not placed): src/100%25\\u{1b}.rs:13. "),
        "GitHub decodes %25 to a single %: {rendered}"
    );
}

#[test]
fn render_literal_percent_sequences_survive_one_decode() {
    // A literal `%0A` in the source text must arrive as `%250A`: the
    // percent itself is escaped, so one parser decode yields the
    // original `%0A` instead of a newline. Blanket URL-decoding the
    // input would be the wrong repair (#4065).
    let mut output = output_with_unknown_finding();
    output.findings[0].recommended_next_step =
        Some("Expect literal %0A and %2C tokens".to_string());

    let rendered = render(&output);

    assert!(
        rendered.contains("Expect literal %250A and %252C tokens"),
        "literal percent sequences must be percent-escaped once: {rendered}"
    );
}

#[test]
fn render_github_paths_are_repo_relative_without_dot_prefix() {
    // Use a platform-correct absolute root so strip_prefix works on both
    // Unix (where /workspace/repo is absolute) and Windows (where it is
    // drive-relative and is_absolute() returns false).
    let abs_root = std::env::temp_dir().join("ripr_github_annotation_test");
    let mut output = output_with_unknown_finding();
    output.root = abs_root.clone();
    output.findings[0].probe.location.file = abs_root.join(".").join("crates/ripr/src/lib.rs");

    let rendered = render(&output);

    assert!(rendered.contains("file=crates/ripr/src/lib.rs,line=13"));
    assert!(!rendered.contains("file=./"));
    assert!(
        !rendered.contains("file=") || !rendered.contains(&abs_root.display().to_string()),
        "absolute root must not appear in the annotation file path: {rendered}"
    );

    let mut nested = output_with_unknown_finding();
    nested.root = PathBuf::from("fixtures/boundary_gap/input");
    nested.findings[0].probe.location.file =
        PathBuf::from("fixtures/boundary_gap/input/src/lib.rs");

    let nested_rendered = render(&nested);

    assert!(nested_rendered.contains("file=fixtures/boundary_gap/input/src/lib.rs,line=13"));
}

#[test]
fn anchored_github_file_names_a_member_root_file_from_the_checkout_top_level() {
    // `--root "$GITHUB_WORKSPACE/crates/app"` (or `--root .` inside the
    // member) used to annotate `file=src/lib.rs`, which GitHub resolves
    // against the workspace top level, so the annotation missed the file.
    let member_root = std::env::temp_dir()
        .join("ripr_github_anchor_test")
        .join("crates/app");
    let mut output = output_with_unknown_finding();
    output.root = member_root.clone();
    output.findings[0].probe.location.file = member_root.join("src/lib.rs");
    let anchor = CheckoutAnchor::below_top_level(PathBuf::from("crates/app"));

    let anchored = render_with_config_anchored(&output, &RiprConfig::default(), &anchor);
    assert!(
        anchored.contains("file=crates/app/src/lib.rs,line=13"),
        "{anchored}"
    );
    // Control: the unanchored render keeps the root-relative spelling.
    assert!(render(&output).contains("file=src/lib.rs,line=13"));
}

#[test]
fn render_uses_notice_for_exposed_and_default_message_without_stop_reason() {
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary::default(),
        findings: vec![Finding {
            analysis_scope: crate::domain::AnalysisScope::Diff,
            confidence_basis: Vec::new(),
            id: "probe:src_lib_rs:21:error_path".to_string(),
            canonical_gap: None,
            probe: Probe {
                before_condition: None,
                id: ProbeId("probe:src_lib_rs:21:error_path".to_string()),
                location: SourceLocation::new("src/lib.rs", 21, 1),
                owner: None,
                family: ProbeFamily::ErrorPath,
                delta: DeltaKind::Control,
                before: Some("ok".to_string()),
                after: Some("err".to_string()),
                expression: "result".to_string(),
                expected_sinks: vec![],
                required_oracles: vec![],
            },
            class: ExposureClass::Exposed,
            ripr: RiprEvidence {
                reach: stage(StageState::Yes, "reachable"),
                infect: stage(StageState::Yes, "infected"),
                propagate: stage(StageState::Yes, "propagated"),
                reveal: RevealEvidence {
                    observe: stage(StageState::Yes, "observed"),
                    discriminate: stage(StageState::Yes, "discriminated"),
                },
            },
            confidence: 1.0,
            evidence: vec![],
            missing: vec![],
            flow_sinks: vec![],
            activation: crate::domain::ActivationEvidence::default(),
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
            source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
            base_line: None,
            base_file: None,
        }],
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
    };

    let rendered = render(&output);

    // An exposed finding is already discriminated; it annotates as a
    // notice, not a warning, by default.
    assert!(rendered.contains("::notice file=src/lib.rs,line=21,title=Changed behavior appears covered by a strong test oracle (ripr exposed)::"));
    assert!(!rendered.contains("::warning "));
    assert!(rendered.contains("Static RIPR exposure finding"));
    assert!(!rendered.contains("Stop reason"));
}

fn weak_signal_output() -> CheckOutput {
    CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary::default(),
        findings: vec![Finding {
            analysis_scope: crate::domain::AnalysisScope::Diff,
            confidence_basis: Vec::new(),
            id: "probe:src_lib_rs:34:weak_signal".to_string(),
            canonical_gap: None,
            probe: Probe {
                before_condition: None,
                id: ProbeId("probe:src_lib_rs:34:weak_signal".to_string()),
                location: SourceLocation::new("src/lib.rs", 34, 1),
                owner: None,
                family: ProbeFamily::Predicate,
                delta: DeltaKind::Control,
                before: Some("x > 0".to_string()),
                after: Some("x >= 0".to_string()),
                expression: "x > 0".to_string(),
                expected_sinks: vec![],
                required_oracles: vec![],
            },
            class: ExposureClass::WeaklyExposed,
            ripr: RiprEvidence {
                reach: stage(StageState::Yes, "reachable"),
                infect: stage(StageState::Yes, "infected"),
                propagate: stage(StageState::Yes, "propagated"),
                reveal: RevealEvidence {
                    observe: stage(StageState::Yes, "observed"),
                    discriminate: stage(StageState::No, "not discriminated"),
                },
            },
            confidence: 0.7,
            evidence: vec![],
            missing: vec![],
            flow_sinks: vec![],
            activation: crate::domain::ActivationEvidence::default(),
            stop_reasons: vec![],
            related_tests_matched_total: None,
            related_tests: vec![],
            recommended_next_step: Some("Add discriminator assertion".to_string()),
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
        }],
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

#[test]
fn render_uses_warning_annotation_for_warning_severity_findings() {
    let output = weak_signal_output();

    let rendered = render(&output);

    assert!(rendered.contains("::warning file=src/lib.rs,line=34,title=Changed behavior may not be caught by the current tests (ripr weakly_exposed)::"));
    assert!(rendered.contains("Add discriminator assertion"));
}

/// #17756: a reached-class finding whose reach is not established is a
/// `notice`, the level the human report prints as `note`, not a configured
/// `warning`. A callee-only reach reads the same way; reach `yes` keeps the
/// `warning` above, and a configured `off` still drops the annotation.
#[test]
fn unconfirmed_reach_finding_annotates_as_notice_like_the_human_note() {
    for class in [
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
    ] {
        for reach in [
            stage(StageState::Weak, "tests share only a name token"),
            stage(StageState::Unknown, "reach not established"),
            stage(
                StageState::Yes,
                &format!(
                    "{}: observes_callee_outcome",
                    crate::domain::CALLEE_ONLY_REACH_PREFIX
                ),
            ),
        ] {
            let mut output = weak_signal_output();
            output.findings[0].class = class.clone();
            output.findings[0].ripr.reach = reach;
            let rendered = render(&output);
            let commands = finding_annotation_commands(&rendered);
            assert_eq!(commands.len(), 1, "{class:?}: {rendered}");
            assert!(
                commands[0].starts_with("::notice file=src/lib.rs,line=34,"),
                "{class:?}: {rendered}"
            );
            assert!(
                !rendered.contains("::warning file="),
                "{class:?}: {rendered}"
            );

            let mut config = RiprConfig::default();
            config.severity.findings.weakly_exposed = crate::config::ConfigSeverity::Off;
            config.severity.findings.reachable_unrevealed = crate::config::ConfigSeverity::Off;
            let off = super::render_with_config(&output, &config);
            assert!(
                finding_annotation_commands(&off).is_empty(),
                "{class:?}: {off}"
            );
        }
    }
}

#[test]
fn render_includes_canonical_gap_id_when_present() {
    let mut output = output_with_unknown_finding();
    output.findings[0].canonical_gap = Some(FindingCanonicalGap {
        id: "gap:python:src/pricing.py:discount:predicate_boundary:predicate:amount>=threshold"
            .to_string(),
        language: "python".to_string(),
        file: "src/pricing.py".to_string(),
        owner: "discount".to_string(),
        behavior_kind: "predicate_boundary".to_string(),
        probe_kind: "predicate".to_string(),
        normalized_discriminator: "amount>=threshold".to_string(),
    });

    let rendered = render(&output);

    assert!(rendered.contains(
        "Canonical gap: `gap:python:src/pricing.py:discount:predicate_boundary:predicate:amount>=threshold`"
    ));
}

#[test]
fn render_caps_a_huge_canonical_gap_id_in_the_annotation() {
    // #13660: the gap id embeds the changed expression; GitHub rejects
    // oversized annotations, so the echoed id is capped with a marker.
    let mut output = output_with_unknown_finding();
    let long = format!(
        "gap:rust:src/lib.rs:f:static_unknown:{}",
        "x+".repeat(50_000)
    );
    output.findings[0].canonical_gap = Some(FindingCanonicalGap {
        id: long.clone(),
        language: "rust".to_string(),
        file: "src/lib.rs".to_string(),
        owner: "f".to_string(),
        behavior_kind: "static_unknown".to_string(),
        probe_kind: "predicate".to_string(),
        normalized_discriminator: "x".to_string(),
    });

    let rendered = render(&output);

    assert!(rendered.contains("… (truncated; full id in --format json)"));
    assert!(!rendered.contains(&long));
    assert!(rendered.len() < 5_000, "{}", rendered.len());
}

#[test]
fn render_includes_preview_actionability_boundary() {
    let mut output = output_with_unknown_finding();
    let finding = &mut output.findings[0];
    finding.language = Some(LanguageId::TypeScript);
    finding.language_status = Some(LanguageStatus::Preview);
    finding.evidence = vec![
        "gap_state: unknown".to_string(),
        "actionability_category: incomplete_repair_packet".to_string(),
        "why_not_actionable: TypeScript preview lacks a complete repair packet contract"
            .to_string(),
        "repair_route: project canonical TypeScript repair packet fields later".to_string(),
        "evidence_needed_to_promote: canonical gap identity and verify command".to_string(),
        "raw_evidence_ref: file=src/lib.ts;line=2;kind=typescript_preview_probe;source_id=probe:src_lib.ts:2:typescript_preview;owner=discountedTotal".to_string(),
    ];

    let rendered = render(&output);

    assert!(rendered.contains(
        "Preview actionability: unknown/incomplete_repair_packet (advisory preview; no repair packet)."
    ));
}

#[test]
fn render_discloses_unanalyzed_working_tree_instead_of_clean_notice() {
    // #5011: the human surface prints UNANALYZED_WORKING_TREE_NOTE and
    // JSON emits "unanalyzed_working_tree": true; the GitHub stream must
    // not read as clean for the same CheckOutput. The full stream is
    // pinned by the fixtures/github_unanalyzed_states golden.
    let mut output = output_with_unknown_finding();
    output.findings.clear();
    output.unanalyzed_working_tree = true;

    let rendered = render(&output);

    assert!(
        !rendered.contains("No static exposure findings found"),
        "{rendered}"
    );
    assert_eq!(
        rendered,
        include_str!(
            "../../../../../fixtures/github_unanalyzed_states/expected/unanalyzed_working_tree.txt"
        )
    );
}

#[test]
fn render_names_the_staging_repair_for_untracked_files() {
    // #5258: `--worktree` diffs tracked edits only, so the warning must
    // not offer it as the remedy for untracked files; it names the
    // staging repair and the files it applies to. The full stream is
    // pinned by the sibling golden.
    let mut output = output_with_unknown_finding();
    output.findings.clear();
    output.unanalyzed_working_tree = true;
    output.untracked_working_tree_source_paths = vec![
        "src/new.rs".to_string(),
        "tests/new.rs".to_string(),
        "Cargo.toml".to_string(),
        "src/other.rs".to_string(),
    ];

    let rendered = render(&output);

    assert!(
        rendered.contains("Untracked files (src/new.rs, tests/new.rs, Cargo.toml and 1 more) are not in either diff yet"),
        "{rendered}"
    );
    assert!(rendered.contains("git add -N <paths>"), "{rendered}");
    assert!(
        !rendered.contains("add `--worktree` to include staged and unstaged edits"),
        "the pre-#5258 wording must not come back: {rendered}"
    );
    assert_eq!(
        rendered,
        include_str!(
            "../../../../../fixtures/github_unanalyzed_states/expected/untracked_working_tree.txt"
        )
    );
}

#[test]
fn render_names_the_force_repair_for_gitignored_files() {
    // #7467: ignored files are invisible to both diffs like untracked
    // files, but plain `git add -N` refuses them, so the warning must
    // name the force intent-to-add repair instead of the plain one.
    let mut output = output_with_unknown_finding();
    output.findings.clear();
    output.ignored_working_tree_source_paths = vec![
        "crates/alpha/src/ignored_gen.rs".to_string(),
        "crates/alpha/target/bgen.rs".to_string(),
    ];

    let rendered = render(&output);

    assert!(
        !rendered.contains("No static exposure findings found"),
        "{rendered}"
    );
    assert!(
        rendered.contains("::warning title=ripr gitignored files not analyzed::Gitignored files (crates/alpha/src/ignored_gen.rs, crates/alpha/target/bgen.rs) are not in the committed-history diff"),
        "{rendered}"
    );
    assert!(rendered.contains("git add -f -N <path>"), "{rendered}");
    assert!(
        !rendered.contains("untracked files not analyzed"),
        "the gitignored warning is its own title: {rendered}"
    );
}

#[test]
fn render_escapes_workflow_commands_in_untracked_paths() {
    // #5398 review: untracked path names are repository-supplied, so a
    // name carrying a workflow-command payload must not break out of the
    // warning; the message is escape_data-encoded.
    let mut output = output_with_unknown_finding();
    output.findings.clear();
    output.unanalyzed_working_tree = true;
    output.untracked_working_tree_source_paths =
        vec!["evil%0A::warning title=pwned::injected".to_string()];

    let rendered = render(&output);

    assert!(
        rendered.contains("evil%250A::warning title=pwned::injected"),
        "the percent must be encoded so the payload stays inert: {rendered}"
    );
    assert!(
        !rendered.contains("evil%0A::"),
        "a raw newline payload must not survive: {rendered}"
    );
    assert_eq!(rendered.lines().count(), 1, "{rendered}");
}

#[test]
fn render_discloses_no_scope_provided_instead_of_clean_notice() {
    // #5011: mirror the human no-scope note; the empty-range variant
    // (#4012) names the compared base instead. The full stream for the
    // no-base case is pinned by the fixtures/github_unanalyzed_states
    // golden.
    let mut output = output_with_unknown_finding();
    output.findings.clear();
    output.no_scope_provided = true;

    let rendered = render(&output);

    assert!(
        !rendered.contains("No static exposure findings found"),
        "{rendered}"
    );
    assert_eq!(
        rendered,
        include_str!(
            "../../../../../fixtures/github_unanalyzed_states/expected/no_scope_provided.txt"
        )
    );

    let mut ranged = output_with_unknown_finding();
    ranged.findings.clear();
    ranged.no_scope_provided = true;
    ranged.base = Some("main".to_string());

    let rendered = render(&ranged);

    assert!(
        !rendered.contains("No static exposure findings found"),
        "{rendered}"
    );
    assert!(
        rendered.contains("`main...HEAD` has no analyzable changed files"),
        "{rendered}"
    );
    assert!(rendered.contains("compared base was `main`"), "{rendered}");
}

#[test]
fn render_discloses_not_analyzed_preview_advisory_instead_of_clean_notice() {
    // #5011: a detected-but-not-analyzed preview advisory records no
    // successful LanguageRun, so the outcome stays "complete" — but the
    // files were not analyzed and the human/JSON/badge surfaces all say
    // the result is NOT clean. The wire string is deliberately
    // unregistered so the recovery text is identical in every
    // feature-lane build (real adapters vary with compile-time
    // features); the full stream is pinned by the
    // fixtures/github_unanalyzed_states golden.
    let mut output = output_with_unknown_finding();
    output.findings.clear();
    output.preview_language_advisories = vec![crate::analysis::PreviewLanguageAdvisory {
        language: "cobol".to_string(),
        file_count: 2,
        sample_paths: vec!["src/a.cobol".to_string(), "src/b.cobol".to_string()],
        changed_paths: Vec::new(),
        javascript_file_count: 0,
        enabled: false,
        nested_packages: Vec::new(),
    }];

    let rendered = render(&output);

    assert!(
        !rendered.contains("No static exposure findings found"),
        "{rendered}"
    );
    assert_eq!(
        rendered,
        include_str!(
            "../../../../../fixtures/github_unanalyzed_states/expected/preview_advisory.txt"
        )
    );

    // Real-language arms: file labels follow the human surface's prose
    // names (#4555), and the recovery text is feature-dependent, so these
    // assert feature-independent fragments only.
    let mut typescript = output_with_unknown_finding();
    typescript.findings.clear();
    typescript.preview_language_advisories = vec![crate::analysis::PreviewLanguageAdvisory {
        language: "typescript".to_string(),
        file_count: 2,
        sample_paths: vec!["src/a.ts".to_string(), "src/b.ts".to_string()],
        changed_paths: Vec::new(),
        javascript_file_count: 0,
        enabled: false,
        nested_packages: Vec::new(),
    }];

    let rendered = render(&typescript);

    assert!(
        !rendered.contains("No static exposure findings found"),
        "{rendered}"
    );
    assert!(
        rendered.starts_with("::warning title=ripr preview advisory::"),
        "{rendered}"
    );
    assert!(rendered.contains("2 TypeScript files"), "{rendered}");
    assert!(
        rendered.contains("files detected but not analyzed"),
        "{rendered}"
    );
    assert!(rendered.contains("not Rust-grade clean"), "{rendered}");

    let mut javascript = output_with_unknown_finding();
    javascript.findings.clear();
    javascript.preview_language_advisories = vec![crate::analysis::PreviewLanguageAdvisory {
        language: "typescript".to_string(),
        file_count: 1,
        sample_paths: vec!["src/a.js".to_string()],
        changed_paths: Vec::new(),
        javascript_file_count: 1,
        enabled: false,
        nested_packages: Vec::new(),
    }];

    let rendered = render(&javascript);

    assert!(
        rendered.contains("1 JavaScript file in scope"),
        "JavaScript-only files take the JavaScript label: {rendered}"
    );
}

#[test]
fn render_preview_actionability_suffix_tracks_repair_packet_readiness() {
    // #5014: the suffix tracks the shared validator's verdict — an
    // approved packet is complete (still advisory); a blocked packet has
    // no repair packet.
    let mut ready = output_with_unknown_finding();
    ready.findings[0] = typescript_preview_finding(true);

    let rendered = render(&ready);

    assert!(
        rendered.contains(
            "Preview actionability: actionable/complete_repair_packet (advisory preview; complete repair packet)."
        ),
        "{rendered}"
    );
    assert!(
        !rendered.contains("no repair packet"),
        "a validator-approved packet must not be called absent: {rendered}"
    );

    let mut blocked = output_with_unknown_finding();
    blocked.findings[0] = typescript_preview_finding(false);

    let rendered = render(&blocked);

    assert!(
        rendered.contains(
            "Preview actionability: unknown/incomplete_repair_packet (advisory preview; no repair packet)."
        ),
        "{rendered}"
    );
}

#[test]
fn render_typescript_card_suffix_tracks_repair_packet_readiness() {
    let mut ready = output_with_unknown_finding();
    ready.findings[0] = typescript_preview_finding(true);

    let rendered = render(&ready);

    assert!(
        rendered.contains("TypeScript preview card: owner `applyDiscount`"),
        "{rendered}"
    );
    assert!(
        rendered.contains("(advisory preview; complete repair packet)."),
        "{rendered}"
    );
    assert!(
        !rendered.contains("no repair packet"),
        "a validator-approved packet must not be called absent: {rendered}"
    );

    let mut blocked = output_with_unknown_finding();
    blocked.findings[0] = typescript_preview_finding(false);

    let rendered = render(&blocked);

    assert!(
        rendered.contains("(advisory preview; no repair packet)."),
        "a blocked packet keeps the pinned suffix: {rendered}"
    );
}

#[test]
fn render_includes_bun_cross_language_grip_annotation() {
    let mut output = output_with_unknown_finding();
    let finding = &mut output.findings[0];
    finding.language = Some(LanguageId::TypeScript);
    finding.language_status = Some(LanguageStatus::Preview);
    finding.evidence = vec![
        "owner: Blob::from_js_without_defer_gc".to_string(),
        "gap_state: static_limitation".to_string(),
        "actionability_category: cross_language_oracle_visibility_unresolved".to_string(),
        "why_not_actionable: TypeScript cross-language preview is a named limitation until the external oracle path is visible".to_string(),
        "repair_route: analysis/cross-language-oracle-visibility".to_string(),
        "evidence_needed_to_promote: bridge calibration and non-preview repair packet contract"
            .to_string(),
        "typescript_bun_ub_bridge_hint: confidence=configured_hint rust_file=src/jsc/Blob.rs rust_owner=Blob::from_js_without_defer_gc rust_boundary=\"array_buffer.shared || array_buffer.resizable\" ts_test_file=test/js/web/fetch/blob.test.ts".to_string(),
        "typescript_bun_ub_bridge_verdict: ts_missing_resizable missing_discriminators=resizable_array_buffer action=route_cross_language_oracle_visibility_limitation suggested_test_file=test/js/web/fetch/blob.test.ts repair_packet_ready=false".to_string(),
        "typescript_bun_ub_cross_language_grip: state=rust_ungripped_ts_missing_discriminator rust_grip=ungripped ts_verdict=ts_missing_resizable action=route_cross_language_oracle_visibility_limitation authority=preview_advisory_only suggested_test_file=test/js/web/fetch/blob.test.ts repair_packet_ready=false".to_string(),
        "typescript_bun_ub_test_placement: rank=1 suggested_test_file=test/js/web/fetch/blob.test.ts reason=\"existing Blob + ArrayBuffer integration tests live there; missing discriminator is resizable ArrayBuffer\" basis=configured_bridge_suggested_test_file,same_js_surface,same_boundary_vocabulary authority=preview_advisory_only repair_packet_ready=false".to_string(),
        "typescript_bun_ub_bridge_hint: confidence=configured_hint rust_file=src/jsc/array_buffer.rs rust_owner=copy_to_unshared rust_boundary=\"array_buffer.shared || array_buffer.resizable\" ts_test_file=test/js/web/fetch/blob.test.ts".to_string(),
        "typescript_bun_ub_bridge_verdict: ts_missing_shared missing_discriminators=shared_array_buffer action=route_cross_language_oracle_visibility_limitation suggested_test_file=test/js/web/fetch/blob.test.ts repair_packet_ready=false".to_string(),
        "typescript_bun_ub_cross_language_grip: state=rust_ungripped_ts_missing_discriminator rust_grip=ungripped ts_verdict=ts_missing_shared action=route_cross_language_oracle_visibility_limitation authority=preview_advisory_only suggested_test_file=test/js/web/fetch/blob.test.ts repair_packet_ready=false".to_string(),
    ];

    let rendered = render(&output);

    assert!(
        rendered.contains("Bun cross-language grip 1/2: rust_ungripped_ts_missing_discriminator")
    );
    assert!(
        rendered.contains("Bun cross-language grip 2/2: rust_ungripped_ts_missing_discriminator")
    );
    assert!(rendered.contains("copy_to_unshared"));
    assert!(rendered.contains("action `route_cross_language_oracle_visibility_limitation`"));
    assert!(rendered.contains("suggested test file `test/js/web/fetch/blob.test.ts`"));
    assert!(rendered.contains("TypeScript placement: rank 1"));
    assert!(rendered.contains("missing discriminator is resizable ArrayBuffer"));
    assert_eq!(
        rendered.matches("TypeScript placement: rank 1").count(),
        1,
        "only the Blob profile may receive placement evidence"
    );
    let copy_profile = rendered
        .split("Bun cross-language grip 2/2:")
        .nth(1)
        .unwrap_or_default();
    assert!(!copy_profile.is_empty(), "expected copy profile annotation");
    assert!(
        !copy_profile.contains("TypeScript placement:"),
        "copy_to_unshared must not receive placement evidence"
    );
    assert!(rendered.contains("(preview advisory)."));
}

#[test]
fn render_includes_python_repair_card_guidance() {
    let rendered = render(&output_with_python_repair_card());

    assert!(rendered.contains("Python repair card: missing discriminator `amount == threshold`"));
    assert!(rendered.contains(
        "add or strengthen `test_calculate_discount_threshold_boundary` in `tests/test_pricing.py`"
    ));
    assert!(rendered.contains(
        "verify `pytest tests/test_pricing.py::test_calculate_discount_threshold_boundary` (preview advisory)."
    ));
    assert!(!rendered.contains("Python no-action"));
}

#[test]
fn render_includes_perl_preview_card_guidance() {
    let rendered = render(&output_with_perl_preview_card());

    assert!(rendered.contains("Perl preview card: missing discriminator `return_value`"));
    assert!(rendered.contains(
        "add `assert the exact returned `return_value` value` at `t/app.t::discount_smoke`"
    ));
    assert!(rendered.contains("verify `prove t/app.t` (preview advisory; no repair packet)."));
    assert!(!rendered.contains("ripr agent receipt --root"));
    assert!(!rendered.contains("perl_allowed_edit_boundary"));
    assert!(!rendered.contains("perl_forbidden_edit_boundary"));
    assert!(!rendered.contains("allowed edit"));
    assert!(!rendered.contains("forbidden edit"));
    assert!(!rendered.contains("perl_repair_card"));
    assert!(!rendered.contains("perl_internal_agent_packet"));
}

#[test]
fn render_includes_python_ordinary_no_action_guidance() {
    let rendered = render(&output_with_python_no_action_findings());

    assert!(rendered.contains(
        "Python no-action: already_observed; Current Python test evidence already observes"
    ));
    assert!(rendered.contains(
        "Python no-action: no_related_test; No related Python test was statically linked"
    ));
    assert!(rendered.contains(
        "Python no-action: heuristic_only; Only heuristic Python related-test proximity was found"
    ));
    assert_eq!(
        rendered
            .matches("No repair card or agent packet emitted")
            .count(),
        3
    );
    assert!(!rendered.contains("Python repair card"));
}

#[test]
fn render_includes_python_static_limit_no_action_guidance() {
    let rendered = render(&output_with_python_static_limit());

    assert!(rendered.contains(
        "Python no-action: static_limit `dynamic_dispatch`; Static limit `dynamic_dispatch` prevents bounded repair routing"
    ));
    assert!(rendered.contains("Stop reason: dynamic_dispatch_unresolved"));
    assert!(rendered.contains("No repair card or agent packet emitted (preview advisory)."));
    assert!(!rendered.contains("Python repair card"));
}

#[test]
fn render_includes_python_static_limit_fallback_no_action_guidance() {
    let mut output = output_with_python_static_limit();
    let finding = &mut output.findings[0];
    finding.missing.clear();
    finding.evidence.clear();

    let rendered = render(&output);

    assert!(rendered.contains(
        "Python no-action: static_limit `dynamic_dispatch`; Python preview reported static limit `dynamic_dispatch` without a bounded repair route."
    ));
    assert!(rendered.contains("No repair card or agent packet emitted (preview advisory)."));
    assert!(!rendered.contains("Python repair card"));
}

#[test]
fn render_skips_policy_suppressed_findings() {
    use crate::output::suppressions::{CheckSuppressionOutcome, SuppressedCheckFinding};
    let mut output = output_with_unknown_finding();
    let finding_id = output.findings[0].id.clone();
    output.suppression = Some(CheckSuppressionOutcome {
        policy_path: "policy/ripr-suppressions.toml".to_string(),
        suppressed: vec![SuppressedCheckFinding {
            finding_id,
            selector: "src/**".to_string(),
        }],
        warnings: Vec::new(),
    });

    let rendered = render(&output);

    // Deliberate re-pin of the former empty-string assertion: suppressed
    // findings stay unannotated, but all-suppressed is not silent (#4393).
    assert_eq!(
        rendered,
        "::notice title=ripr::Annotated 0 of 1 static exposure finding(s); 1 suppressed by policy policy/ripr-suppressions.toml. Run `ripr check --format human-full` to list every finding.\n",
    );
    assert!(!rendered.contains("file=src/lib.rs"));
    assert!(
        !rendered.contains("No static exposure findings found"),
        "all-suppressed is not an empty run: {rendered}"
    );
    // The notice names a format that really lists the finding (#21372).
    let full = crate::output::human::render_full_with_config(&output, &RiprConfig::default());
    assert!(
        full.contains("Suppressed by policy (policy/ripr-suppressions.toml): 1 finding(s)\n  - ")
            && full.contains("(selector: src/**)"),
        "human-full lists the suppressed finding: {full}"
    );
}

#[test]
fn render_over_broad_src_policy_keeps_unmatched_annotation() {
    // Over-broad `src/**` hides every src finding; a tests/ finding
    // outside that glob must still annotate. This rejects both silence
    // and "any suppression blanks the whole stream" (#4393).
    use crate::output::suppressions::{CheckSuppressionOutcome, SuppressedCheckFinding};
    let mut output = output_with_unknown_finding();
    let template = output.findings[0].clone();
    let mut src_other = template.clone();
    src_other.id = "probe:src_other_rs:4:static_unknown".to_string();
    src_other.probe.location = SourceLocation::new("src/other.rs", 4, 1);
    let mut tests_other = template;
    tests_other.id = "probe:tests_other_rs:8:static_unknown".to_string();
    tests_other.probe.location = SourceLocation::new("tests/other.rs", 8, 1);
    let src_lib_id = output.findings[0].id.clone();
    output.findings = vec![output.findings[0].clone(), src_other, tests_other];
    output.suppression = Some(CheckSuppressionOutcome {
        policy_path: "policy/over-broad.toml".to_string(),
        suppressed: vec![
            SuppressedCheckFinding {
                finding_id: src_lib_id,
                selector: "src/**".to_string(),
            },
            SuppressedCheckFinding {
                finding_id: "probe:src_other_rs:4:static_unknown".to_string(),
                selector: "src/**".to_string(),
            },
        ],
        warnings: Vec::new(),
    });

    let rendered = render(&output);

    assert_eq!(
        rendered.lines().next(),
        Some(
            "::notice title=ripr::Annotated 1 of 3 static exposure finding(s); 2 suppressed by policy policy/over-broad.toml. Run `ripr check --format human-full` to list every finding."
        ),
        "{rendered}"
    );
    assert!(
        !rendered.contains("file=src/lib.rs") && !rendered.contains("file=src/other.rs"),
        "over-broad src/** must not annotate src findings: {rendered}"
    );
    assert!(
        rendered.contains("file=tests/other.rs"),
        "a finding outside the over-broad glob must stay annotated: {rendered}"
    );
    assert!(
        !rendered.contains("No static exposure findings found"),
        "{rendered}"
    );
}

#[test]
fn render_discloses_annotations_past_github_display_limit_first() {
    let mut output = output_with_unknown_finding();
    let template = output.findings[0].clone();
    output.findings = (0..12)
        .map(|index| {
            let mut finding = template.clone();
            finding.probe.location.line = 100 + index;
            finding
        })
        .collect();

    let rendered = render(&output);
    let lines = rendered.lines().collect::<Vec<_>>();

    // The disclosure must precede the per-finding notices: GitHub keeps
    // the first ten notices of a step, so a trailing one is never shown.
    assert_eq!(
        lines.first().copied(),
        Some(
            "::notice title=ripr::Emitted 12 notice annotations; GitHub displays at most 10 per level in one step, so some are not shown. Run `ripr check --format human-full` to list every finding."
        ),
        "{rendered}"
    );
    assert_eq!(lines.len(), 13, "{rendered}");
}

#[test]
fn render_limit_notice_fires_at_eleven_and_follows_the_denominator() {
    use crate::output::suppressions::{CheckSuppressionOutcome, SuppressedCheckFinding};
    let mut output = output_with_unknown_finding();
    let template = output.findings[0].clone();
    // Twelve findings, one suppressed: eleven notices remain, one past
    // the display limit, and the denominator notice is also due.
    output.findings = (0..12)
        .map(|index| {
            let mut finding = template.clone();
            finding.id = format!("finding-{index}");
            finding.probe.location.line = 100 + index;
            finding
        })
        .collect();
    output.suppression = Some(CheckSuppressionOutcome {
        policy_path: "policy/ripr-suppressions.toml".to_string(),
        suppressed: vec![SuppressedCheckFinding {
            finding_id: "finding-0".to_string(),
            selector: "src/**".to_string(),
        }],
        warnings: Vec::new(),
    });

    let rendered = render(&output);
    let lines = rendered.lines().collect::<Vec<_>>();

    assert_eq!(
        lines.get(..2),
        Some(
            &[
                "::notice title=ripr::Annotated 11 of 12 static exposure finding(s); 1 suppressed by policy policy/ripr-suppressions.toml. Run `ripr check --format human-full` to list every finding.",
                "::notice title=ripr::Emitted 11 notice annotations; GitHub displays at most 10 per level in one step, so some are not shown. Run `ripr check --format human-full` to list every finding.",
            ][..]
        ),
        "{rendered}"
    );
    assert_eq!(lines.len(), 13, "{rendered}");
}

#[test]
fn render_within_github_display_limit_emits_no_limit_notice() {
    let mut output = output_with_unknown_finding();
    let template = output.findings[0].clone();
    output.findings = (0..10)
        .map(|index| {
            let mut finding = template.clone();
            finding.probe.location.line = 100 + index;
            finding
        })
        .collect();

    let rendered = render(&output);

    assert!(!rendered.contains("GitHub displays at most"), "{rendered}");
    assert_eq!(rendered.lines().count(), 10, "{rendered}");
}

#[test]
fn render_without_suppression_policy_emits_no_denominator_notice() {
    let rendered = render(&output_with_unknown_finding());

    assert!(rendered.contains("file=src/lib.rs"));
    assert!(
        !rendered.contains("Annotated "),
        "a fully annotated run needs no denominator: {rendered}"
    );
}

/// The located annotation lines of a rendered stream.
fn located_annotations(rendered: &str) -> Vec<&str> {
    rendered
        .lines()
        .filter(|line| line.contains(" file="))
        .collect()
}

fn with_probe(base: &Finding, id: &str, line: usize, class: ExposureClass) -> Finding {
    let mut finding = base.clone();
    finding.id = id.to_string();
    finding.probe.id = ProbeId(id.to_string());
    finding.probe.location = SourceLocation::new("src/lib.rs", line, 1);
    finding.class = class;
    finding
}

/// #14302: two probes of one class on one line render one annotation that
/// says it stands for the other, the group SARIF folds (#11219). Another
/// line, or another class on the same line, keeps its own annotation, and
/// the kept finding does not depend on the order findings arrive in.
#[test]
fn same_line_same_class_findings_fold_into_one_annotation() -> Result<(), String> {
    let mut output = output_with_unknown_finding();
    let base = output.findings[0].clone();
    let unknown = ExposureClass::StaticUnknown;
    output.findings = vec![
        with_probe(&base, "probe:b:return_value", 13, unknown.clone()),
        with_probe(&base, "probe:a:predicate", 13, unknown.clone()),
        with_probe(&base, "probe:c:predicate", 14, unknown.clone()),
        with_probe(&base, "probe:d:predicate", 13, ExposureClass::WeaklyExposed),
    ];
    let rendered = render(&output);
    let located = located_annotations(&rendered);
    assert_eq!(located.len(), 3, "{rendered}");
    let line_13_unknown = located
        .iter()
        .filter(|line| line.contains(",line=13,title=Static analysis could not judge this change (ripr static_unknown)::"))
        .collect::<Vec<_>>();
    assert_eq!(line_13_unknown.len(), 1, "{rendered}");
    assert!(
        line_13_unknown[0].contains("Also covers 1 more probe of this change on this line."),
        "{rendered}"
    );
    assert!(
        located.iter().any(|line| line.contains(
            ",line=14,title=Static analysis could not judge this change (ripr static_unknown)::"
        ) && !line.contains("Also covers")),
        "{rendered}"
    );
    assert!(
        located
            .iter()
            .any(|line| line.contains(",line=13,title=Changed behavior may not be caught by the current tests (ripr weakly_exposed)::")
                && !line.contains("Also covers")),
        "{rendered}"
    );
    // Folding alone adds no denominator notice: the kept annotation names it.
    assert!(!rendered.contains("Annotated "), "{rendered}");

    // Annotations follow the findings' order; which one is kept does not.
    output.findings.reverse();
    let reversed = render(&output);
    let mut forward_lines = rendered.lines().collect::<Vec<_>>();
    let mut reversed_lines = reversed.lines().collect::<Vec<_>>();
    forward_lines.sort_unstable();
    reversed_lines.sort_unstable();
    assert_eq!(
        reversed_lines, forward_lines,
        "the fold must not depend on order"
    );
    Ok(())
}

/// The denominator still adds up when it is printed for another reason.
#[test]
fn the_denominator_counts_folded_findings() {
    let mut output = output_with_unknown_finding();
    let base = output.findings[0].clone();
    let unknown = ExposureClass::StaticUnknown;
    // On the folded line, so a base-side finding neither keeps nor folds.
    let mut base_side = with_probe(&base, "probe:0:base", 13, unknown.clone());
    base_side.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    output.findings = vec![
        with_probe(&base, "probe:a:predicate", 13, unknown.clone()),
        with_probe(&base, "probe:b:return_value", 13, unknown),
        base_side,
    ];
    let rendered = render(&output);
    assert!(
        rendered.contains(
            "Annotated 1 of 3 static exposure finding(s); 1 not current in this change (base-side or unresolved evidence); 1 folded into an annotation of the same class on the same line."
        ),
        "{rendered}"
    );
}

/// #14302 review: a fold must not drop a folded finding's canonical gap.
/// Two probes of one edit carry different gap ids; the one annotation
/// names both, the kept finding's first.
#[test]
fn a_fold_keeps_every_folded_canonical_gap_id() {
    let mut output = output_with_unknown_finding();
    let base = output.findings[0].clone();
    let unknown = ExposureClass::StaticUnknown;
    let gap = |id: &str| crate::domain::FindingCanonicalGap {
        id: id.to_string(),
        language: "rust".to_string(),
        file: "src/lib.rs".to_string(),
        owner: "f".to_string(),
        behavior_kind: "predicate_boundary".to_string(),
        probe_kind: "predicate".to_string(),
        normalized_discriminator: "x".to_string(),
    };
    // Probe kinds mint different gap ids for one edit (`a.len() == 0`).
    let mut first = with_probe(&base, "probe:a:predicate", 13, unknown.clone());
    first.canonical_gap = Some(gap("gap:rust:predicate"));
    let mut second = with_probe(&base, "probe:b:return_value", 13, unknown);
    second.canonical_gap = Some(gap("gap:rust:return_value"));
    output.findings = vec![second, first];
    let rendered = render(&output);
    let located = located_annotations(&rendered);
    assert_eq!(located.len(), 1, "{rendered}");
    assert!(
        located[0].contains("Also covers 1 more probe of this change on this line."),
        "{rendered}"
    );
    assert!(
        located[0].contains(
            " Canonical gap: `gap:rust:predicate`. Also canonical gap: `gap:rust:return_value`"
        ),
        "{rendered}"
    );
}

/// #14302 review: the fold groups by the rendered `file=` path, so two
/// spellings of one file share a line, and roles follow each finding's
/// place, so a repeated id neither blocks a fold nor crosses lines.
#[test]
fn fold_groups_by_rendered_path_and_finding_place() {
    let mut output = output_with_unknown_finding();
    let base = output.findings[0].clone();
    let unknown = ExposureClass::StaticUnknown;
    let mut dotted = with_probe(&base, "probe:b:return_value", 13, unknown.clone());
    dotted.probe.location = SourceLocation::new("./src/lib.rs", 13, 1);
    output.findings = vec![
        with_probe(&base, "probe:a:predicate", 13, unknown.clone()),
        dotted,
    ];
    let rendered = render(&output);
    let located = located_annotations(&rendered);
    assert_eq!(located.len(), 1, "{rendered}");
    assert!(
        located[0].contains("Also covers 1 more probe"),
        "{rendered}"
    );

    // One id on two lines: each line keeps its own annotation.
    let mut first = with_probe(&base, "probe:same", 13, unknown.clone());
    let mut second = with_probe(&base, "probe:same", 14, unknown.clone());
    first.id = "finding:dup".to_string();
    second.id = "finding:dup".to_string();
    // One id twice on line 15: they still fold into one annotation.
    let mut third = with_probe(&base, "probe:x", 15, unknown.clone());
    let mut fourth = with_probe(&base, "probe:y", 15, unknown);
    third.id = "finding:twin".to_string();
    fourth.id = "finding:twin".to_string();
    output.findings = vec![first, second, third, fourth];
    let rendered = render(&output);
    let located = located_annotations(&rendered);
    assert_eq!(located.len(), 3, "{rendered}");
    let covers = |line: usize| {
        located
            .iter()
            .any(|text| text.contains(&format!(",line={line},")) && text.contains("Also covers"))
    };
    assert!(!covers(13) && !covers(14) && covers(15), "{rendered}");
}

/// #14302 review: a finding with its own repair card never folds, so two
/// same-line, same-class card findings keep one card annotation each.
#[test]
fn card_findings_on_one_line_never_fold() {
    let mut output = output_with_perl_preview_card();
    let first = output.findings[0].clone();
    assert!(
        crate::output::perl_gap_record_projection::perl_preview_projection_for(&first).is_some(),
        "fixture carries a card"
    );
    let mut second = first.clone();
    second.id = format!("{}:second", first.id);
    second.probe.id = ProbeId(second.id.clone());
    output.findings = vec![first, second];
    let rendered = render(&output);
    let located = located_annotations(&rendered);
    assert_eq!(located.len(), 2, "{rendered}");
    assert!(
        located
            .iter()
            .all(|line| line.contains("Perl preview card:") && !line.contains("Also covers")),
        "{rendered}"
    );
}

fn output_with_unknown_finding() -> CheckOutput {
    CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary::default(),
        findings: vec![Finding {
            analysis_scope: crate::domain::AnalysisScope::Diff,
            confidence_basis: Vec::new(),
            id: "probe:src_lib_rs:13:static_unknown".to_string(),
            canonical_gap: None,
            probe: Probe {
                before_condition: None,
                id: ProbeId("probe:src_lib_rs:13:static_unknown".to_string()),
                location: SourceLocation::new("src/lib.rs", 13, 1),
                owner: None,
                family: ProbeFamily::StaticUnknown,
                delta: DeltaKind::Unknown,
                before: None,
                after: None,
                expression: "opaque".to_string(),
                expected_sinks: vec![],
                required_oracles: vec![],
            },
            class: ExposureClass::StaticUnknown,
            ripr: RiprEvidence {
                reach: stage(StageState::Unknown, "reach unknown"),
                infect: stage(StageState::Unknown, "infection unknown"),
                propagate: stage(StageState::Unknown, "propagation unknown"),
                reveal: RevealEvidence {
                    observe: stage(StageState::Unknown, "observe unknown"),
                    discriminate: stage(StageState::Unknown, "discriminate unknown"),
                },
            },
            confidence: 0.2,
            evidence: vec![],
            missing: vec![],
            flow_sinks: vec![],
            activation: crate::domain::ActivationEvidence::default(),
            stop_reasons: vec![],
            related_tests_matched_total: None,
            related_tests: vec![],
            recommended_next_step: Some(
                "Add: case, with 100% coverage\nthen verify\routcome".to_string(),
            ),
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
        }],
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

/// Build a TypeScript preview finding. With `complete_packet`, the
/// evidence satisfies the shared repair-packet validator so
/// `preview_actionability_for` reports `repair_packet_ready: true`
/// (same recipe as the human surface's complete-packet fixture).
fn typescript_preview_finding(complete_packet: bool) -> Finding {
    let mut finding = output_with_unknown_finding().findings[0].clone();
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
        // The call behind `result` hits the boundary.
        finding.evidence.extend(
            [
                "typescript_oracle_local_call: applyDiscount(100, 100)",
                "typescript_oracle_evidence_ref: tests/discount.test.ts:5",
                "typescript_boundary_parameters: parameter=amount;index=0;operand=threshold;operand_index=1",
            ]
            .map(str::to_string),
        );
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

fn output_with_python_repair_card() -> CheckOutput {
    let mut output = output_with_unknown_finding();
    let finding = &mut output.findings[0];
    finding.id = "probe:src_pricing.py:2:python_preview".to_string();
    finding.canonical_gap = Some(FindingCanonicalGap {
        id: "gap:python:src/pricing.py:calculate_discount:predicate_boundary:predicate:amount>=threshold"
            .to_string(),
        language: "python".to_string(),
        file: "src/pricing.py".to_string(),
        owner: "calculate_discount".to_string(),
        behavior_kind: "predicate_boundary".to_string(),
        probe_kind: "predicate".to_string(),
        normalized_discriminator: "amount>=threshold".to_string(),
    });
    finding.probe = Probe {
        before_condition: None,
        id: ProbeId("probe:src_pricing.py:2:python_preview".to_string()),
        location: SourceLocation::new("src/pricing.py", 2, 5),
        owner: None,
        family: ProbeFamily::Predicate,
        delta: DeltaKind::Control,
        before: Some("amount > threshold".to_string()),
        after: Some("amount >= threshold".to_string()),
        expression: "amount >= threshold".to_string(),
        expected_sinks: vec!["return_value".to_string()],
        required_oracles: vec!["exact boundary assertion".to_string()],
    };
    finding.class = ExposureClass::WeaklyExposed;
    finding.activation.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "amount == threshold".to_string(),
        reason: "no related test calls the equality boundary".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }];
    finding.evidence = vec![
        "suggested_test_file: tests/test_pricing.py".to_string(),
        "suggested_test_name: test_calculate_discount_threshold_boundary".to_string(),
        "suggested_test_node_id: tests/test_pricing.py::test_calculate_discount_threshold_boundary"
            .to_string(),
        "suggested_verify_command: pytest tests/test_pricing.py::test_calculate_discount_threshold_boundary"
            .to_string(),
        "suggested_verify_command_confidence: high".to_string(),
    ];
    finding.related_tests = vec![RelatedTest {
        name: "test_calculate_discount_threshold_boundary".to_string(),
        file: PathBuf::from("tests/test_pricing.py"),
        line: 6,
        oracle: Some("assert result".to_string()),
        oracle_kind: OracleKind::SmokeOnly,
        oracle_strength: OracleStrength::Weak,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }];
    finding.language = Some(LanguageId::Python);
    finding.language_status = Some(LanguageStatus::Preview);
    finding.recommended_next_step = Some("Add a Python boundary assertion".to_string());
    output
}

fn output_with_perl_preview_card() -> CheckOutput {
    let mut output = output_with_unknown_finding();
    let finding = &mut output.findings[0];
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
            "Perl fact packet links the related test to the changed owner",
        ),
        infect: stage(
            StageState::Yes,
            "Changed return value reaches the owner result",
        ),
        propagate: stage(
            StageState::Yes,
            "Return value can propagate to Test::More assertion",
        ),
        reveal: RevealEvidence {
            observe: stage(StageState::Yes, "Related test reaches the changed owner"),
            discriminate: stage(StageState::Weak, "Exact return discriminator is missing"),
        },
    };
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
    finding.language = Some(LanguageId::Perl);
    finding.language_status = Some(LanguageStatus::Preview);
    finding.recommended_next_step = Some("Add a focused Perl assertion.".to_string());
    output
}

fn output_with_python_no_action_findings() -> CheckOutput {
    let base = output_with_unknown_finding();
    CheckOutput {
        findings: vec![
            python_no_action_finding(
                "probe:src_pricing.py:2:already_observed",
                ExposureClass::Exposed,
                2,
            ),
            python_no_action_finding(
                "probe:src_pricing.py:4:no_related",
                ExposureClass::NoStaticPath,
                4,
            ),
            python_heuristic_only_finding(),
        ],
        ..base
    }
}

fn python_no_action_finding(id: &str, class: ExposureClass, line: usize) -> Finding {
    let mut finding = output_with_unknown_finding().findings[0].clone();
    finding.id = id.to_string();
    finding.probe.id = ProbeId(id.to_string());
    finding.probe.location = SourceLocation::new("src/pricing.py", line, 1);
    finding.probe.owner = Some(SymbolId("python:src/pricing.py::discount".to_string()));
    finding.probe.family = ProbeFamily::Predicate;
    finding.probe.delta = DeltaKind::Control;
    finding.probe.expression = "amount >= threshold".to_string();
    finding.class = class;
    finding.evidence.clear();
    finding.missing.clear();
    finding.related_tests.clear();
    finding.recommended_next_step = None;
    finding.language = Some(LanguageId::Python);
    finding.language_status = Some(LanguageStatus::Preview);
    finding
}

fn python_heuristic_only_finding() -> Finding {
    let mut finding = python_no_action_finding(
        "probe:src_pricing.py:6:heuristic",
        ExposureClass::WeaklyExposed,
        6,
    );
    finding.evidence = vec!["related_test_uncertain: test_name_similarity".to_string()];
    finding.ripr.reach = stage(StageState::Weak, "heuristic Python test link by file name");
    finding
}

fn output_with_python_static_limit() -> CheckOutput {
    let mut output = output_with_unknown_finding();
    let finding = &mut output.findings[0];
    finding.id = "probe:src_runtime.py:2:python_static_limit".to_string();
    finding.probe.id = ProbeId("probe:src_runtime.py:2:python_static_limit".to_string());
    finding.probe.location = SourceLocation::new("src/runtime.py", 2, 1);
    finding.probe.owner = Some(SymbolId("python:src/runtime.py::dispatch".to_string()));
    finding.probe.expression = "return getattr(handler, name)(payload)".to_string();
    finding.class = ExposureClass::StaticUnknown;
    finding.language = Some(LanguageId::Python);
    finding.language_status = Some(LanguageStatus::Preview);
    finding.static_limit_kind = Some(StaticLimitKind::DynamicDispatch);
    finding.missing = vec![
        "Static limit `dynamic_dispatch` prevents bounded repair routing because syntax alone cannot resolve runtime getattr dispatch.".to_string(),
    ];
    finding.stop_reasons = vec![StopReason::DynamicDispatchUnresolved];
    output
}

fn stage(state: StageState, reason: &str) -> StageEvidence {
    StageEvidence {
        static_limit_kind: None,
        state,
        confidence: Confidence::Low,
        summary: reason.to_string(),
        ..Default::default()
    }
}

#[test]
fn render_normalizes_backslash_location_path_to_forward_slash() {
    let output = CheckOutput {
        value_origins: Default::default(),
        harness_projections: Vec::new(),
        schema_version: "0.1".to_string(),
        tool: "ripr".to_string(),
        mode: Mode::Draft,
        root: PathBuf::from("repo"),
        base: None,
        summary: Summary::default(),
        findings: vec![Finding {
            analysis_scope: crate::domain::AnalysisScope::Diff,
            confidence_basis: Vec::new(),
            id: "probe:src_pricing_ts:5:predicate".to_string(),
            canonical_gap: None,
            probe: Probe {
                before_condition: None,
                id: ProbeId("probe:src_pricing_ts:5:predicate".to_string()),
                location: SourceLocation::new(PathBuf::from(r"src\pricing.ts"), 5, 1),
                owner: None,
                family: ProbeFamily::Predicate,
                delta: DeltaKind::Control,
                before: None,
                after: None,
                expression: "x > 0".to_string(),
                expected_sinks: vec![],
                required_oracles: vec![],
            },
            class: ExposureClass::WeaklyExposed,
            ripr: RiprEvidence {
                reach: stage(StageState::Yes, "reachable"),
                infect: stage(StageState::Yes, "infected"),
                propagate: stage(StageState::Yes, "propagated"),
                reveal: RevealEvidence {
                    observe: stage(StageState::Yes, "observed"),
                    discriminate: stage(StageState::No, "not discriminated"),
                },
            },
            confidence: 0.7,
            evidence: vec![],
            missing: vec![],
            flow_sinks: vec![],
            activation: crate::domain::ActivationEvidence::default(),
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
            source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
            base_line: None,
            base_file: None,
        }],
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
    };

    let rendered = render(&output);

    // A backslash is a separator on Windows. On Unix it is a file-name
    // byte (#15908): the stable `%5C` marker goes back to the raw `\`
    // so the annotation is placed on the file Git tracks.
    let expected = if cfg!(unix) {
        r"file=src\pricing.ts,"
    } else {
        "file=src/pricing.ts,"
    };
    assert!(
        rendered.contains(expected),
        "expected {expected} in github annotation; got:\n{rendered}"
    );
    assert!(
        !rendered.contains("not placed") && !rendered.contains("%5C"),
        "the annotation must be placed on the file; got:\n{rendered}"
    );
}

#[test]
fn base_deleted_findings_emit_no_github_annotations() -> Result<(), String> {
    // RIPR-SPEC-0152: annotations are current PR obligations; the
    // candidate-current twin keeps its annotation.
    let mut base = output_with_unknown_finding();
    let Some(finding) = base.findings.first_mut() else {
        return Err("fixture finding expected".to_string());
    };
    finding.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    let annotations = super::render_with_config(&base, &crate::config::RiprConfig::default());
    assert!(
        !annotations.contains("::notice file=src/lib.rs")
            && !annotations.contains("::warning file=src/lib.rs"),
        "base-deleted finding must not annotate: {annotations}"
    );
    assert!(
        annotations.contains(
            "::notice title=ripr::Annotated 0 of 1 static exposure finding(s); 1 not current in this change"
        ),
        "an all-base-side run still carries a denominator (#4393): {annotations}"
    );

    let mut current = output_with_unknown_finding();
    if let Some(finding) = current.findings.first_mut() {
        finding.source_currentness = crate::domain::SourceCurrentness::CandidateCurrent;
    }
    let annotations = super::render_with_config(&current, &crate::config::RiprConfig::default());
    assert!(
        annotations.contains("::notice file=src/lib.rs"),
        "candidate-current twin keeps its annotation"
    );
    Ok(())
}

#[test]
fn infection_unknown_without_established_reach_annotates_as_notice() {
    // #18971: the class premise is "a test reaches the change"; without reach
    // the configured warning is shown as a notice, like the human report.
    for reach in [
        stage(StageState::Weak, "tests share only a name token"),
        stage(StageState::Unknown, "reach not established"),
    ] {
        let mut output = weak_signal_output();
        output.findings[0].class = ExposureClass::InfectionUnknown;
        output.findings[0].ripr.reach = reach;
        let rendered = render(&output);
        let commands = finding_annotation_commands(&rendered);
        assert_eq!(commands.len(), 1, "{rendered}");
        assert!(
            commands[0].starts_with("::notice file=src/lib.rs,line=34,"),
            "{rendered}"
        );
    }
    // Control: established reach keeps the configured warning.
    let mut reached = weak_signal_output();
    reached.findings[0].class = ExposureClass::InfectionUnknown;
    let rendered = render(&reached);
    let commands = finding_annotation_commands(&rendered);
    assert_eq!(commands.len(), 1, "{rendered}");
    assert!(
        commands[0].starts_with("::warning file=src/lib.rs,line=34,"),
        "{rendered}"
    );
}

/// #21856: GitHub workflow commands cannot point at the human-only not-credited
/// note; the annotation must name the skipping statement itself.
#[test]
fn github_annotation_inlines_not_credited_reason() {
    const GUARDED_SKIP_REASON: &str = "the assertion is inside a block that an earlier `if std::env::var(\"SKIP_FEES\").is_ok() { return; }` can skip";
    const NOT_CREDITED_REFERRER_STEP: &str = "ripr did not credit the `assert_eq!` in fees at src/lib.rs:10; the \"not credited\" note says why. That shape can keep the assertion from checking the change: move the check before the conditional return or onto a path that always runs.";
    let mut output = weak_signal_output();
    let finding = &mut output.findings[0];
    finding.class = ExposureClass::ReachableUnrevealed;
    finding.ripr.reveal.observe = stage(
        StageState::No,
        crate::domain::ASSERTION_CONTEXT_UNESTABLISHED,
    );
    finding.recommended_next_step = Some(NOT_CREDITED_REFERRER_STEP.to_string());
    finding.evidence = vec![format!(
        "{}{}",
        crate::domain::ASSERTION_NOT_CREDITED_PREFIX,
        format!("`assert_eq!` in fees at src/lib.rs:10: {GUARDED_SKIP_REASON}")
    )];
    let rendered = render(&output);
    let commands = finding_annotation_commands(&rendered);
    assert_eq!(commands.len(), 1, "{rendered}");
    let annotation = commands[0];
    // Workflow commands use `::` only around the property block; the message
    // may contain Rust paths such as `std::env::var` (#22197).
    let rest = annotation.strip_prefix("::").unwrap_or(annotation);
    let data = rest.split_once("::").map_or("", |(_, data)| data);
    assert!(data.contains("SKIP_FEES"), "{annotation}");
    assert!(
        !data.contains("\"not credited\" note says why"),
        "{annotation}"
    );
}
