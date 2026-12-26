#![cfg(not(ripr_lib_test_skip = "app"))]
use super::*;
use crate::app::Mode;
use std::path::PathBuf;

const SAMPLE_LIST_COMMAND: &str = "ripr check --format json";

fn sample_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/sample")
}

fn sample_diff_input() -> CheckInput {
    let root = sample_root();
    CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("example.diff")),
        mode: Mode::Draft,
        ..CheckInput::default()
    }
}

fn fixture_diff_input(name: &str) -> CheckInput {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("fixtures")
        .join(name);
    CheckInput {
        root: fixture.join("input"),
        diff_file: Some(fixture.join("diff.patch")),
        mode: Mode::Draft,
        ..CheckInput::default()
    }
}

/// #18348: the trimmed record's pointer re-runs the explain run's own scope
/// (root and diff), not a bare `ripr check` from whatever directory the
/// reader is in.
fn require_scoped_full_record_pointer(rendered: &str, fixture_name: &str) -> Result<(), String> {
    let Some(command) = rendered
        .lines()
        .find_map(|line| line.strip_prefix("  full record: "))
    else {
        return Err(format!(
            "no full record pointer in explain output:\n{rendered}"
        ));
    };
    let scoped = command.starts_with("ripr check --root ")
        && command.contains(fixture_name)
        && command.contains(" --diff ")
        && command.ends_with(" --format human-full");
    if scoped {
        Ok(())
    } else {
        Err(format!(
            "full record pointer is not scoped to the explain run: {command}"
        ))
    }
}

fn require_contains(rendered: &str, needle: &str) -> Result<(), String> {
    if rendered.contains(needle) {
        Ok(())
    } else {
        Err(format!(
            "expected rendered explain output to contain {needle:?}"
        ))
    }
}

fn require_not_contains(rendered: &str, needle: &str) -> Result<(), String> {
    if rendered.contains(needle) {
        Err(format!(
            "expected rendered explain output to omit {needle:?}"
        ))
    } else {
        Ok(())
    }
}

fn explain_fixture(name: &str, selector: &str) -> Result<String, String> {
    let mut input = fixture_diff_input(name);
    let config = crate::config::load_for_root(&input.root)?;
    crate::config::apply_to_check_input(
        &mut input,
        &config,
        crate::config::CheckInputExplicit::default(),
    );
    explain_finding_with_config(input, selector, &config)
}

#[test]
fn explain_finding_with_input_renders_selected_finding() -> Result<(), String> {
    let rendered = explain_finding_with_input(
        sample_diff_input(),
        "probe:crates_ripr_examples_sample_src_lib.rs:error_path:a776c683",
    )?;

    assert!(rendered.contains("Static exposure"));
    assert!(rendered.contains("no_static_path"));
    assert!(rendered.contains("InvoiceError::InvalidCurrency"));
    // #7937: the expectation goes through the same rendering owners the
    // drill-in builder uses (`bound_root` for the analyzed root,
    // `bound_root_path` + `root_path_display` for the diff file, then
    // `shell_arg`). Re-deriving the spelling from `Path::display`
    // asserted the renderer's POSIX form against the renderer's own
    // Windows form: a native-separator display spelling versus the
    // stable-separator bound spelling, so the pin failed only where it
    // was already honest.
    let root = crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
        &sample_root().display().to_string(),
    ));
    let diff =
        crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::root_path_display(
            &crate::agent::loop_commands::bound_root_path(&sample_root().join("example.diff")),
        ));
    assert!(rendered.contains(
        &format!(
            "Next: ripr context --root {root} --diff {diff} --at probe:crates_ripr_examples_sample_src_lib.rs:error_path:a776c683"
        )
    ));
    Ok(())
}

fn outcome_of_kind(
    kind: crate::analysis_outcome::AnalysisOutcomeKind,
    limitations: Vec<crate::analysis_outcome::AnalysisLimitation>,
) -> Result<crate::analysis_outcome::AnalysisOutcome, String> {
    crate::analysis_outcome::AnalysisOutcome::new(
        kind,
        crate::analysis_outcome::AnalysisIdentity::default(),
        crate::analysis_outcome::AnalysisOutcomeCounts::default(),
        limitations,
    )
}

#[test]
fn fresh_run_incomplete_reads_an_incomplete_producer_outcome() -> Result<(), String> {
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcomeKind, AnalysisRecovery,
        AnalysisRecoveryKind, AnalysisStage,
    };
    // #14406: an oversized or malformed diff leaves no language-run or
    // preview record, only the producer outcome; the location-miss hint
    // must still read that run as incomplete.
    let mut output = crate::app::check_workspace(sample_diff_input())?;
    output.language_runs.clear();
    output.preview_language_advisories.clear();
    // The sample has no Cargo.toml, so its own outcome is partial (the
    // path-dependency graph is unavailable) and already reads incomplete.
    assert!(fresh_run_incomplete(&output));
    let Some(outcome) = output.analysis_outcome.as_mut() else {
        return Err("the sample run carries a producer outcome".to_string());
    };
    outcome.kind = AnalysisOutcomeKind::CompleteWithFindings;
    assert!(!fresh_run_incomplete(&output));
    output.analysis_outcome = None;
    assert!(!fresh_run_incomplete(&output));
    output.analysis_outcome = Some(outcome_of_kind(
        AnalysisOutcomeKind::PartialWithLimitations,
        vec![AnalysisLimitation::new(
            AnalysisLimitationKind::DiffScopeOversized,
            AnalysisStage::DiffLoad,
            AnalysisRecovery::new(AnalysisRecoveryKind::NarrowDiff, "Narrow the diff.")?,
        )],
    )?);
    assert!(fresh_run_incomplete(&output));
    Ok(())
}

#[test]
#[cfg(feature = "lang-typescript")]
fn explain_finding_renders_typescript_actionable_packet_field_note() -> Result<(), String> {
    let rendered = explain_fixture(
        "ts_repair_packet_complete",
        "probe:src_discount.ts:typescript_preview:2396aec1",
    )?;

    require_contains(&rendered, "TypeScript repair packet (advisory)")?;
    require_contains(&rendered, "repair packet ready: true")?;
    require_contains(
        &rendered,
        "canonical gap: gap:typescript:typescript_preview:2396aec1",
    )?;
    require_contains(&rendered, "edit surface: tests/discount.test.ts")?;
    require_contains(
        &rendered,
        "verify: npx --no-install jest --coverage=false tests/discount.test.ts",
    )?;
    require_contains(
        &rendered,
        "receipt: ripr receipt write --gap gap:typescript:typescript_preview:2396aec1 ",
    )?;
    require_not_contains(&rendered, "ripr outcome")?;
    require_contains(&rendered, "authority: preview_advisory_only")?;
    require_not_contains(&rendered, "status: not actionable")?;
    // #18348 trims only a blocked record; an actionable one keeps it whole.
    require_not_contains(&rendered, "full record:")?;
    Ok(())
}

#[test]
#[cfg(feature = "lang-typescript")]
fn explain_finding_renders_typescript_blocked_packet_limitation() -> Result<(), String> {
    let fixture_name = "ts_static_limit";
    let rendered = explain_fixture(
        fixture_name,
        "probe:src_cache.ts:typescript_preview:bac50022",
    )?;

    // #18348: explain states the blocked packet once, in plain words, and
    // leaves the producer's internal record to `check --format human-full`.
    require_contains(&rendered, "repair packet ready: false")?;
    require_contains(
        &rendered,
        "why not actionable: static limit `dynamic_dispatch` prevents bounded TypeScript repair guidance",
    )?;
    require_scoped_full_record_pointer(&rendered, fixture_name)?;
    for internal in [
        "authority: preview_advisory_only\n",
        "gap state:",
        "category:",
        "missing fields:",
        "evidence needed:",
        "raw evidence:",
        "repair route:",
        "next capability needed:",
        "TypeScript repair packet (advisory)",
    ] {
        require_not_contains(&rendered, internal)?;
    }
    require_not_contains(
        &rendered,
        "canonical gap: gap:typescript:typescript_preview:bac50022",
    )?;
    Ok(())
}

/// #18348: a blocked record that still projects a non-delegatable target
/// shape keeps that shape in explain, without the limitation and analyzer
/// next-capability lines the trimmed Preview actionability block replaces.
#[test]
#[cfg(feature = "lang-typescript")]
fn explain_finding_keeps_typescript_blocked_target_shape() -> Result<(), String> {
    let fixture_name = "ts_repair_packet_boundary_unreachable";
    let rendered = explain_fixture(
        fixture_name,
        "probe:src_auth.ts:typescript_preview:23e9836b",
    )?;

    require_contains(&rendered, "repair packet ready: false")?;
    require_scoped_full_record_pointer(&rendered, fixture_name)?;
    require_contains(&rendered, "TypeScript repair packet (advisory)")?;
    require_contains(&rendered, "status: not actionable")?;
    require_contains(
        &rendered,
        "target shape (not delegatable): expect(login(/* boundary input for user.length == 3 */)).toBe(expected)",
    )?;
    require_not_contains(&rendered, "  limitation: ")?;
    require_not_contains(&rendered, "next capability needed:")?;
    require_not_contains(&rendered, "repair route:")?;
    Ok(())
}

/// #8166 Slice B: `collection_argument_plain` carries two findings at
/// `src/lib.rs:3` (`call_deletion` and `side_effect`). A location
/// selector naming that line must refuse as ambiguous with the bounded
/// candidate set, never silently render the first match.
#[test]
fn explain_shared_location_refuses_as_ambiguous_naming_candidates() {
    let result = explain_fixture("collection_argument_plain", "src/lib.rs:3");
    let message = result
        .err()
        .unwrap_or_else(|| "ambiguous location must refuse, not render".to_string());
    assert!(
        message.contains("matched 2 findings"),
        "ambiguous refusal must name the match count: {message}"
    );
    assert!(
        message.contains("probe:src_lib.rs:call_deletion:1f64eda5"),
        "ambiguous refusal must name the first candidate: {message}"
    );
    assert!(
        message.contains("probe:src_lib.rs:side_effect:3ceb2918"),
        "ambiguous refusal must name the second candidate: {message}"
    );
    assert!(
        !message.contains("base-side"),
        "candidate-side ids carry no base-side mark: {message}"
    );
}

/// #15271: when one of the findings at a location is base-side evidence,
/// the refusal marks that id so the reader can pick the edit target.
#[test]
fn ambiguous_refusal_marks_base_side_candidates() -> Result<(), String> {
    let output = fixture_check_output("collection_argument_plain")?;
    let mut findings: Vec<crate::domain::Finding> = output.findings.clone();
    if findings.len() < 2 {
        return Err(format!("fixture keeps two findings: {}", findings.len()));
    }
    findings[0].source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    let refs: Vec<&crate::domain::Finding> = findings.iter().take(2).collect();
    let message = ambiguous_finding_match("src/lib.rs:3", &refs, "ripr check --json");
    let marked = format!(
        "{} (base-side: deleted or moved code, not an edit target)",
        findings[0].id
    );
    assert!(message.contains(&marked), "{message}");
    assert_eq!(message.matches("base-side").count(), 1, "{message}");
    assert!(message.contains(&findings[1].id), "{message}");
    Ok(())
}

fn fixture_check_output(name: &str) -> Result<CheckOutput, String> {
    let mut input = fixture_diff_input(name);
    let config = crate::config::load_for_root(&input.root)?;
    crate::config::apply_to_check_input(
        &mut input,
        &config,
        crate::config::CheckInputExplicit::default(),
    );
    check_with_progress(input, &config, AnalysisProgressScope::Diff, None)
}

/// Every `file:line` the same-file clause tells the user to retry with:
/// the list after `is at` / `are at`, up to `. Retry with`.
fn advised_retry_locations(cause: &str) -> Vec<String> {
    let Some((head, _)) = cause.split_once(". Retry with one of those locations") else {
        return Vec::new();
    };
    // After `of that file: ` comes `it is at`, `they are at` or the
    // bounded `the 5 nearest of 7 are`, then the list.
    let scope = head
        .split_once("of that file: ")
        .map_or("", |(_, scope)| scope);
    let listed = scope
        .strip_prefix("it is at ")
        .or_else(|| scope.strip_prefix("they are at "))
        .or_else(|| scope.split_once(" are ").map(|(_, listed)| listed))
        .unwrap_or("");
    listed
        .split(", ")
        .filter(|location| !location.is_empty())
        .map(str::to_string)
        .collect()
}

/// #14492: `collection_argument_plain` has two findings at
/// `src/lib.rs:3` and none elsewhere. A miss on another line of that
/// file must not tell the user to retry `src/lib.rs:3`, which refuses as
/// ambiguous; it points at probe ids instead. With a uniquely held line
/// added, only that line is offered for retry.
#[test]
fn same_file_retry_advice_names_only_uniquely_selectable_lines() -> Result<(), String> {
    let mut output = fixture_check_output("collection_argument_plain")?;
    let shared: Vec<_> = output
        .findings
        .iter()
        .filter(|finding| finding.probe.location.line == 3)
        .collect();
    if shared.len() != 2 || output.findings.len() != 2 {
        return Err(format!(
            "fixture must hold exactly two findings, both at line 3: {:?}",
            output
                .findings
                .iter()
                .map(|finding| (&finding.id, finding.probe.location.line))
                .collect::<Vec<_>>()
        ));
    }
    if !matches!(
        super::super::selector::select_finding(&output.findings, "src/lib.rs:3"),
        FindingSelection::Ambiguous(_)
    ) {
        return Err("src/lib.rs:3 must be ambiguous in the fixture".to_string());
    }

    let cause = location_miss_cause("src/lib.rs:1", &output)
        .map(|cause| cause.text)
        .ok_or("a same-file miss must carry a cause")?;
    require_contains(
        &cause,
        "src/lib.rs:3 holds several findings, so select one there by its probe id",
    )?;
    require_not_contains(&cause, "Retry with one of those locations")?;

    // Add a uniquely held line: it is offered, the shared one is not.
    let mut unique = output.findings[0].clone();
    unique.id = "probe:src_lib.rs:unique_line:00000007".to_string();
    unique.probe.id = crate::domain::ProbeId(unique.id.clone());
    unique.probe.location.line = 7;
    unique.canonical_gap = None;
    output.findings.push(unique);
    let cause = location_miss_cause("src/lib.rs:5", &output)
        .map(|cause| cause.text)
        .ok_or("a same-file miss must carry a cause")?;
    let advised = advised_retry_locations(&cause);
    if advised.is_empty() {
        return Err(format!("the uniquely held line must be offered: {cause}"));
    }
    for location in &advised {
        if !matches!(
            super::super::selector::select_finding(&output.findings, location),
            FindingSelection::Unique(_)
        ) {
            return Err(format!(
                "advised retry {location:?} does not select exactly one finding: {cause}"
            ));
        }
    }
    require_contains(
        &cause,
        "it is at src/lib.rs:7. Retry with one of those locations",
    )?;
    require_contains(
        &cause,
        "; src/lib.rs:3 holds several findings, so select one there by its probe id",
    )?;

    // More uniquely held lines than the clause lists: the bounded form
    // still offers only unique locations, and the shared line stays out.
    for line in [20, 21, 22, 23, 24, 25] {
        let mut extra = output.findings[0].clone();
        extra.id = format!("probe:src_lib.rs:unique_line:000000{line}");
        extra.probe.id = crate::domain::ProbeId(extra.id.clone());
        extra.probe.location.line = line;
        extra.canonical_gap = None;
        output.findings.push(extra);
    }
    let cause = location_miss_cause("src/lib.rs:30", &output)
        .map(|cause| cause.text)
        .ok_or("a same-file miss must carry a cause")?;
    require_contains(&cause, "the 5 nearest of 7 are ")?;
    let advised = advised_retry_locations(&cause);
    if advised.len() != 5 {
        return Err(format!("the bounded list must offer 5 locations: {cause}"));
    }
    for location in &advised {
        if !matches!(
            super::super::selector::select_finding(&output.findings, location),
            FindingSelection::Unique(_)
        ) {
            return Err(format!(
                "advised retry {location:?} does not select exactly one finding: {cause}"
            ));
        }
    }
    require_contains(
        &cause,
        "; src/lib.rs:3 holds several findings, so select one there by its probe id",
    )
}

/// #14676: a selector whose path names a finding file in the wrong
/// ASCII case gets no disk-probe cause. On a case-insensitive filesystem
/// that probe would call the file present with "no finding", against the
/// #14416 hint naming its findings; the deferral happens before the
/// probe, so this Linux test pins the same outcome every filesystem gets.
#[test]
fn wrong_case_selector_defers_the_cause_to_the_case_hint() -> Result<(), String> {
    let output = fixture_check_output("collection_argument_plain")?;
    if !output
        .findings
        .iter()
        .any(|finding| finding.probe.location.file.ends_with("src/lib.rs"))
    {
        return Err("fixture must hold a finding in src/lib.rs".to_string());
    }
    for selector in ["SRC/Lib.rs:9", "Lib.rs:9"] {
        if let Some(cause) = location_miss_cause(selector, &output) {
            return Err(format!(
                "{selector}: a wrong-case finding file gets no probe cause: {}",
                cause.text
            ));
        }
        let hint = super::super::selector::location_miss_hint(
            &output.findings,
            &output.root,
            selector,
            super::super::selector::ScopeCompleteness::Complete,
        )
        .ok_or_else(|| format!("{selector}: the case hint must speak"))?;
        require_contains(&hint, "Paths match case-sensitively.")?;
        require_contains(&hint, "Findings in src/lib.rs are on line 3")?;
    }
    // Control: a path matching no finding file in any case keeps its cause.
    let cause = location_miss_cause("src/other.rs:9", &output)
        .map(|cause| cause.text)
        .ok_or("an unrelated path keeps its cause")?;
    require_contains(&cause, "is not the path of a file from the analyzed root")?;

    // The assembled fresh-run miss the CLI prints: the case hint alone,
    // with no probe clause from either filesystem outcome.
    let message = match explain_fixture("collection_argument_plain", "SRC/Lib.rs:9") {
        Ok(rendered) => return Err(format!("SRC/Lib.rs:9 must miss: {rendered}")),
        Err(message) => message,
    };
    for wanted in [
        "no finding matched \"SRC/Lib.rs:9\"",
        "Paths match case-sensitively.",
        "Findings in src/lib.rs are on line 3",
    ] {
        if !message.contains(wanted) {
            return Err(format!("assembled miss lacks {wanted:?}: {message}"));
        }
    }
    for unwanted in [
        "exists, but this run has no finding",
        "is not the path of a file from the analyzed root",
    ] {
        if message.contains(unwanted) {
            return Err(format!("assembled miss carries {unwanted:?}: {message}"));
        }
    }

    // A bare wrong-case name matching an extensionless finding file gets
    // no hint (the hint needs a path shape), so the cause must stay.
    let mut output = output;
    let mut makefile = output.findings[0].clone();
    makefile.probe.location.file = output.root.join("Makefile");
    output.findings.push(makefile);
    let hint = super::super::selector::location_miss_hint(
        &output.findings,
        &output.root,
        "MAKEFILE:3",
        super::super::selector::ScopeCompleteness::Complete,
    );
    if hint.is_some() {
        return Err(format!("a bare name gets no hint: {hint:?}"));
    }
    if location_miss_cause("MAKEFILE:3", &output).is_none() {
        return Err("MAKEFILE:3 gets no hint, so it must keep a cause".to_string());
    }
    Ok(())
}

/// #14511: the cause defers a `file:line:column` selector to the hint
/// through the shared detector, and an all-digit extensionless path is
/// not mistaken for a column form.
#[test]
fn column_forms_defer_to_the_hint_and_digit_paths_keep_a_cause() -> Result<(), String> {
    let output = fixture_check_output("collection_argument_plain")?;
    for selector in ["src/lib.rs:3:5", "Makefile:3:5"] {
        if location_miss_cause(selector, &output).is_some() {
            return Err(format!(
                "{selector} is a column form; the hint speaks for it"
            ));
        }
        let hint = super::super::selector::location_miss_hint(
            &output.findings,
            &output.root,
            selector,
            super::super::selector::ScopeCompleteness::Complete,
        )
        .ok_or_else(|| format!("{selector}: a column form must get a hint"))?;
        require_contains(&hint, "Selectors are file:line; drop the column.")?;
    }
    for selector in ["src/2024:10", "2024:10"] {
        if location_miss_cause(selector, &output).is_none() {
            return Err(format!("{selector} is file:line and must keep a cause"));
        }
    }
    Ok(())
}

/// #8166 Slice B: a unique canonical gap identity resolves exactly the
/// finding that carries it.
#[test]
fn explain_gap_identity_resolves_its_unique_finding() -> Result<(), String> {
    let rendered = explain_fixture(
        "collection_argument_plain",
        "gap:rust:src/lib.rs:add:call_deletion:call_deletion:v.push_x*1",
    )?;
    require_contains(&rendered, "probe:src_lib.rs:call_deletion:1f64eda5")?;
    require_not_contains(&rendered, "probe:src_lib.rs:side_effect:3ceb2918")
}

/// #8166 Slice B: zero matches still refuse with the no-match message,
/// including a 16-hex seam-shaped selector that names no finding in the
/// selected diff.
#[test]
fn crafted_seam_prefixed_selector_never_reaches_a_suggested_command() {
    for selector in ["seam:$(touch pwned)", "seam:0123456789abcdeg", "seam:`id`"] {
        let message = no_finding_matched(selector, SAMPLE_LIST_COMMAND, None);
        assert!(!message.contains("ripr repair"), "{message}");
        assert!(
            message.contains("to list available finding ids"),
            "{message}"
        );
    }
    let message = no_finding_matched("seam:0123456789abcdef", SAMPLE_LIST_COMMAND, None);
    assert!(
        message.contains("`ripr repair 0123456789abcdef`"),
        "{message}"
    );
}

/// #9244 item 10: a bare word with no colon names neither a finding id
/// nor a location, so the miss says what a selector looks like. Ids and
/// well-formed `file:line` selectors keep their existing wording.
#[test]
fn bare_word_selector_miss_names_the_accepted_selector_forms() {
    let message = no_finding_matched("nocolon", SAMPLE_LIST_COMMAND, None);
    assert!(
        message
            .contains("give a finding id from `ripr check`, or a file location like src/lib.rs:12"),
        "{message}"
    );
    assert!(message.contains("src/lib.rs:12"), "{message}");
    assert!(
        message.contains("to list available finding ids"),
        "{message}"
    );
    for selector in ["probe:not-a-real-id", "src/lib.rs:12"] {
        let message = no_finding_matched(selector, SAMPLE_LIST_COMMAND, None);
        assert!(
            !message.contains("give a finding id from"),
            "{selector}: {message}"
        );
    }
}

#[test]
fn explain_unmatched_and_seam_shaped_selectors_refuse_as_no_match() {
    for selector in ["probe:not-a-real-id", "0123456789abcdef"] {
        let result = explain_fixture("collection_argument_plain", selector);
        let message = result.err().unwrap_or_default();
        let seam_shaped = selector == "0123456789abcdef";
        assert_eq!(
            message.contains("this looks like a seam id"),
            seam_shaped,
            "seam-id hint only for seam-shaped selectors: {message}"
        );
        assert_eq!(
            message.contains("to list available finding ids"),
            !seam_shaped,
            "finding-id miss keeps the check hint, seam id drops it: {message}"
        );
        if !seam_shaped {
            assert!(
                message.contains("--format json"),
                "finding-id miss must suggest documented json format flag: {message}"
            );
            assert!(
                !message.contains(" --json`"),
                "explain must not suggest bare --json alias in list hint: {message}"
            );
        }
        if seam_shaped {
            assert!(
                message.contains("ripr repair 0123456789abcdef"),
                "{message}"
            );
            assert!(
                message.contains("ripr agent repair --seam-id 0123456789abcdef")
                    && message.contains("--phase before"),
                "{message}"
            );
            assert!(message.contains("--root "), "{message}");
        }
    }
    for selector in ["probe:not-a-real-id", "0123456789abcdef"] {
        let result = explain_fixture("collection_argument_plain", selector);
        let message = result
            .err()
            .unwrap_or_else(|| format!("unmatched selector {selector} must refuse"));
        assert!(
            message.contains(&format!("no finding matched {selector:?}")),
            "zero-match refusal must keep the no-match message for {selector}: {message}"
        );
    }
}

#[test]
fn explain_list_command_rewrites_json_alias_suffix() {
    assert_eq!(
        explain_list_command("ripr check --root ./x --json"),
        "ripr check --root ./x --format json"
    );
    assert_eq!(
        explain_list_command("ripr check --format json"),
        "ripr check --format json"
    );
}

#[test]
fn explain_finding_public_wrapper_reports_invalid_root() {
    let result = explain_finding(Path::new("missing-ripr-root-for-explain"), "probe:missing");

    // #3952: a missing root must fail as a missing root, not as an
    // unresolvable default base.
    assert!(
        result
            .err()
            .is_some_and(|err| err.contains("does not exist or is not a directory"))
    );
}
