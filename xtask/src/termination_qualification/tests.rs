use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use super::assess::{Observed, assess};
#[cfg(unix)]
use super::command::build_packet;
use super::command::{Options, aggregate, family_counts, packet_digest, parse_args};
use super::corpus::{Case, Expect, Route, all_cases};
use super::model::{
    Aggregate, Control, ControlKind, Family, Packet, Role, Row, RowResult, Subjects, render_json,
    render_markdown,
};

type TestResult = Result<(), String>;

fn case_named(id: &str) -> Result<Case, String> {
    all_cases()
        .into_iter()
        .find(|case| case.id == id)
        .ok_or_else(|| format!("no corpus case named {id}"))
}

fn observe<'a>(stdout: &'a str, _stderr: &'a str, artifact: Option<&'a str>) -> Observed<'a> {
    Observed {
        exit_code: Some(0),
        stdout,
        artifact,
    }
}

fn check_json(findings: &[&str], limitations: &str, complete: bool) -> String {
    let findings = findings
        .iter()
        .map(|file| format!("{{\"canonical_gap\":{{\"file\":\"{file}\"}}}}"))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"findings\":[{findings}],\"analysis_outcome\":{{\"analysis_complete\":{complete},\"outcome\":{{\"limitations\":[{limitations}]}}}}}}"
    )
}

fn python_limitation(path: &str, detail: &str, kind: &str) -> String {
    format!("{{\"kind\":\"{kind}\",\"path\":\"{path}\",\"bounded_detail\":\"{detail}\"}}")
}

#[test]
fn corpus_ids_are_unique_and_every_family_has_a_discriminator() -> TestResult {
    let cases = all_cases();
    let ids: BTreeSet<&str> = cases.iter().map(|case| case.id.as_str()).collect();
    if ids.len() != cases.len() {
        return Err("duplicate corpus case ids".to_string());
    }
    for family in Family::ALL {
        let discriminators = cases
            .iter()
            .filter(|case| case.family == family && case.role == Role::Discriminator)
            .count();
        if discriminators == 0 {
            return Err(format!("{} has no discriminator row", family.as_str()));
        }
    }
    Ok(())
}

#[test]
fn corpus_covers_every_issue_required_shape() -> TestResult {
    let cases = all_cases();
    let shapes: BTreeSet<&str> = cases.iter().map(|case| case.shape).collect();
    for required in [
        "nested_blocks",
        "nested_if",
        "parentheses",
        "closures",
        "prefix_operators",
        "generic_arguments",
        "else_if_chain",
        "binary_operator_chain",
        "binary_operator_run",
        "ternary_run",
        "unary_not_run",
        "elif_chain",
        "multiline_binary_run",
        "backslash_continuation_run",
        "deep_but_supported",
        "comment_string_operator_elif_lookalikes",
    ] {
        if !shapes.contains(required) {
            return Err(format!("corpus lacks required shape {required}"));
        }
    }
    Ok(())
}

/// `ripr` reports every generated skip under one limitation wording, so the
/// harness cannot read an exclusion's cause from it. It attributes the cause by
/// experiment instead: a file is only credited as excluded by the configured
/// pattern if the same path is analyzed under a nonmatching pattern, which rules
/// out a naming convention or generator header as the cause.
#[test]
fn every_generated_exclusion_is_paired_with_an_analyzed_run_of_the_same_path() -> TestResult {
    let cases = all_cases();
    let analyzed: BTreeSet<&str> = cases
        .iter()
        .filter(|case| matches!(case.expect, Expect::GeneratedNotExcluded))
        .map(|case| case.changed.as_str())
        .collect();
    let excluded: Vec<&str> = cases
        .iter()
        .filter(|case| matches!(case.expect, Expect::GeneratedExcluded))
        .map(|case| case.changed.as_str())
        .collect();
    if excluded.is_empty() {
        return Err("corpus has no generated-exclusion row".to_string());
    }
    let unpaired: Vec<&str> = excluded
        .into_iter()
        .filter(|path| !analyzed.contains(path))
        .collect();
    if unpaired.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "generated exclusions with no analyzed run of the same path: {unpaired:?}"
        ))
    }
}

#[test]
fn rust_cases_exercise_both_routes_and_the_pilot_reads_an_artifact() -> TestResult {
    let check = case_named("rust-nested-blocks-over-budget.check")?;
    let pilot = case_named("rust-nested-blocks-over-budget.pilot")?;
    if check.route != Route::Check || pilot.route != Route::Pilot {
        return Err("route mismatch".to_string());
    }
    if pilot.artifact.is_none() {
        return Err("pilot case must read its repo-exposure artifact".to_string());
    }
    if !matches!(pilot.expect, Expect::TypedLimitation { .. }) {
        return Err("pilot over-budget row must expect a typed limitation".to_string());
    }
    Ok(())
}

#[test]
fn python_cases_exercise_check_sarif_and_pilot_first_use_routes() -> TestResult {
    let check = case_named("python-binary-operator-run-over-budget.check")?;
    let sarif = case_named("python-binary-operator-run-over-budget.sarif")?;
    let pilot = case_named("python-binary-operator-run-over-budget.pilot")?;
    if check.route != Route::Check
        || sarif.route != Route::CheckSarif
        || pilot.route != Route::Pilot
    {
        return Err("route mismatch".to_string());
    }
    if !matches!(check.expect, Expect::TypedLimitation { .. })
        || !matches!(sarif.expect, Expect::TypedLimitation { .. })
    {
        return Err("check and sarif must expect the typed parse_budget limitation".to_string());
    }
    if !matches!(pilot.expect, Expect::PilotPythonFirstUse) {
        return Err("pilot must expect the Python first-use route".to_string());
    }
    Ok(())
}

#[test]
fn corpus_inputs_are_deterministic_and_the_hostile_file_is_outside_the_diff() -> TestResult {
    let first = all_cases();
    let second = all_cases();
    for (left, right) in first.iter().zip(&second) {
        if left.files != right.files {
            return Err(format!("{} generated different bytes twice", left.id));
        }
        let diff = left
            .files
            .iter()
            .find(|(path, _)| path == super::corpus::DIFF_FILE)
            .map(|(_, bytes)| String::from_utf8_lossy(bytes).to_string())
            .ok_or_else(|| format!("{} has no diff", left.id))?;
        if let Some(hostile) = &left.hostile
            && diff.contains(hostile.as_str())
        {
            return Err(format!("{} names its hostile file in the diff", left.id));
        }
        if !diff.contains(left.changed.as_str()) {
            return Err(format!("{} diff does not change {}", left.id, left.changed));
        }
    }
    Ok(())
}

#[test]
fn python_typed_limitation_passes_only_with_all_evidence() -> TestResult {
    let case = case_named("python-elif-chain-over-budget.check")?;
    let limitation = python_limitation(
        "src/deep.py",
        "parse_budget: syntax tree depth estimate exceeded 256",
        "language_scope_unsupported",
    );
    let good = check_json(&["src/app.py"], &limitation, false);
    let result = assess(&case, &observe(&good, "", None));
    if result.result != RowResult::PassedTypedLimitation {
        return Err(format!("good output classified {:?}", result.result));
    }
    if result.declined_files != 1 || result.findings_reported != 1 {
        return Err("subject counts were not retained".to_string());
    }

    let clean = check_json(&["src/app.py"], "", true);
    let missing = assess(&case, &observe(&clean, "", None));
    if missing.result != RowResult::MissingOrFalseCleanLimitation {
        return Err(format!("false clean classified {:?}", missing.result));
    }

    let still_complete = check_json(&["src/app.py"], &limitation, true);
    let incomplete = assess(&case, &observe(&still_complete, "", None));
    if incomplete.result != RowResult::MissingOrFalseCleanLimitation {
        return Err(format!(
            "limitation with complete=true classified {:?}",
            incomplete.result
        ));
    }

    let lost = check_json(&[], &limitation, false);
    let wrong = assess(&case, &observe(&lost, "", None));
    if wrong.result != RowResult::WrongSubject {
        return Err(format!(
            "lost changed finding classified {:?}",
            wrong.result
        ));
    }

    let other_class = python_limitation("src/deep.py", "parse_budget: x", "some_other_kind");
    let drifted = check_json(&["src/app.py"], &other_class, false);
    if assess(&case, &observe(&drifted, "", None)).result != RowResult::SemanticFailure {
        return Err("a different limitation class must not pass".to_string());
    }

    let not_json = assess(&case, &observe("ripr: ok", "", None));
    if not_json.result != RowResult::SemanticFailure {
        return Err(format!("non-JSON classified {:?}", not_json.result));
    }
    Ok(())
}

#[test]
fn supported_rows_reject_a_limitation_that_names_the_input() -> TestResult {
    let case = case_named("python-supported-control.check")?;
    let limitation = python_limitation(
        "src/deep.py",
        "parse_budget: nesting depth exceeded 128",
        "language_scope_unsupported",
    );
    let over = check_json(&["src/app.py"], &limitation, false);
    if assess(&case, &observe(&over, "", None)).result != RowResult::SemanticFailure {
        return Err("a false limit on a supported file must fail".to_string());
    }
    let clean = check_json(&["src/app.py"], "", true);
    if assess(&case, &observe(&clean, "", None)).result != RowResult::PassedSupportedAnalysis {
        return Err("a clean supported run must pass".to_string());
    }
    let empty = check_json(&[], "", true);
    if assess(&case, &observe(&empty, "", None)).result != RowResult::WrongSubject {
        return Err("a supported run that lost the changed finding must fail".to_string());
    }
    Ok(())
}

const DECLINED_SUMMARY: &str = "{\"status\":\"complete\",\"declined_rust_files\":{\"file_count\":1,\"files\":[{\"path\":\"src/deep.rs\",\"reason\":\"static limit rust_nesting_budget: estimated nesting depth 10001 exceeds the 256-level parse budget\"}]}}";
const DECLINED_ARTIFACT: &str = "{\"run_status\":\"limited_declined_files\",\"limitations\":[{\"category\":\"rust_files_declined\",\"declined_file_count\":1,\"declined_files\":[{\"path\":\"src/deep.rs\",\"reason\":\"static limit rust_nesting_budget: estimated nesting depth 10001 exceeds the 256-level parse budget\"}]}],\"seams\":[{\"seam_id\":\"a\",\"file\":\"src/lib.rs\",\"grip_class\":\"strongly_gripped\"}]}";
const COMPLETE_ARTIFACT: &str = "{\"run_status\":\"complete\",\"seams\":[{\"seam_id\":\"a\",\"file\":\"src/lib.rs\",\"grip_class\":\"strongly_gripped\"}]}";

#[test]
fn rust_pilot_requires_the_declined_field_the_limited_status_and_the_unaffected_seam() -> TestResult
{
    let case = case_named("rust-parentheses-over-budget.pilot")?;
    let good = assess(
        &case,
        &observe(DECLINED_SUMMARY, "", Some(DECLINED_ARTIFACT)),
    );
    if good.result != RowResult::PassedTypedLimitation {
        return Err(format!("good pilot classified {:?}", good.result));
    }
    if good.artifact_projection.is_none() {
        return Err("pilot must project its artifact deterministically".to_string());
    }

    // The old stderr-only shape is exactly the false-complete defect.
    let stderr_only =
        "ripr: src/deep.rs: static limit rust_nesting_budget: estimated nesting depth 10001";
    let silent = assess(
        &case,
        &observe(
            "{\"status\":\"complete\"}",
            stderr_only,
            Some(COMPLETE_ARTIFACT),
        ),
    );
    if silent.result != RowResult::MissingOrFalseCleanLimitation {
        return Err(format!("stderr-only pilot classified {:?}", silent.result));
    }

    let status_complete = assess(
        &case,
        &observe(DECLINED_SUMMARY, "", Some(COMPLETE_ARTIFACT)),
    );
    if status_complete.result != RowResult::MissingOrFalseCleanLimitation {
        return Err(format!(
            "complete run_status with a declined file classified {:?}",
            status_complete.result
        ));
    }

    let no_seams = "{\"run_status\":\"limited_declined_files\",\"limitations\":[{\"category\":\"rust_files_declined\",\"declined_file_count\":1,\"declined_files\":[{\"path\":\"src/deep.rs\",\"reason\":\"static limit rust_nesting_budget: estimated nesting depth 10001 exceeds the 256-level parse budget\"}]}],\"seams\":[]}";
    let lost = assess(&case, &observe(DECLINED_SUMMARY, "", Some(no_seams)));
    if lost.result != RowResult::WrongSubject {
        return Err(format!("lost seam classified {:?}", lost.result));
    }

    // The summary names the hostile file but the artifact only another one.
    let wrong_artifact = DECLINED_ARTIFACT.replace("src/deep.rs", "src/other.rs");
    let mismatched = assess(&case, &observe(DECLINED_SUMMARY, "", Some(&wrong_artifact)));
    if mismatched.result != RowResult::MissingOrFalseCleanLimitation {
        return Err(format!(
            "an artifact naming another file classified {:?}",
            mismatched.result
        ));
    }

    let control = case_named("rust-supported-control.pilot")?;
    // Any declined file, whichever path, fails a supported row.
    let other_summary = DECLINED_SUMMARY.replace("src/deep.rs", "src/other.rs");
    let other_decline = assess(
        &control,
        &observe(&other_summary, "", Some(COMPLETE_ARTIFACT)),
    );
    if other_decline.result != RowResult::SemanticFailure {
        return Err(format!(
            "a decline of another file on a supported row classified {:?}",
            other_decline.result
        ));
    }
    let false_limit = assess(
        &control,
        &observe(DECLINED_SUMMARY, "", Some(DECLINED_ARTIFACT)),
    );
    if false_limit.result != RowResult::SemanticFailure {
        return Err(format!(
            "declined entry on a supported file classified {:?}",
            false_limit.result
        ));
    }
    let clean = assess(
        &control,
        &observe("{\"status\":\"complete\"}", "", Some(COMPLETE_ARTIFACT)),
    );
    if clean.result != RowResult::PassedSupportedAnalysis {
        return Err(format!(
            "clean supported pilot classified {:?}",
            clean.result
        ));
    }
    Ok(())
}

#[test]
fn rust_pilot_rejects_a_decline_the_two_surfaces_do_not_agree_on() -> TestResult {
    let case = case_named("rust-parentheses-over-budget.pilot")?;
    let reason = "static limit rust_nesting_budget: estimated nesting depth 10001 exceeds the 256-level parse budget";
    let cases = [
        (
            "the wrong token in the artifact reason",
            DECLINED_SUMMARY.to_string(),
            DECLINED_ARTIFACT.replace("rust_nesting_budget", "some_other_limit"),
        ),
        (
            "the wrong token in both reasons",
            DECLINED_SUMMARY.replace("rust_nesting_budget", "some_other_limit"),
            DECLINED_ARTIFACT.replace("rust_nesting_budget", "some_other_limit"),
        ),
        (
            "different reasons on the two surfaces",
            DECLINED_SUMMARY.to_string(),
            DECLINED_ARTIFACT.replace("exceeds the 256-level", "exceeds the 128-level"),
        ),
        (
            "an artifact count that disagrees with its list",
            DECLINED_SUMMARY.to_string(),
            DECLINED_ARTIFACT.replace("\"declined_file_count\":1", "\"declined_file_count\":2"),
        ),
        (
            "a summary count that disagrees with its list",
            DECLINED_SUMMARY.replace("\"file_count\":1", "\"file_count\":2"),
            DECLINED_ARTIFACT.to_string(),
        ),
        (
            "an artifact with no count",
            DECLINED_SUMMARY.to_string(),
            DECLINED_ARTIFACT.replace("\"declined_file_count\":1,", ""),
        ),
        (
            "a limited status with no rust_files_declined limitation",
            DECLINED_SUMMARY.to_string(),
            DECLINED_ARTIFACT.replace("rust_files_declined", "generated_rust_source_skipped"),
        ),
        (
            "the decline reported twice in the artifact",
            DECLINED_SUMMARY.to_string(),
            DECLINED_ARTIFACT.replace(
                "\"limitations\":[",
                &format!(
                    "\"limitations\":[{{\"category\":\"rust_files_declined\",\"declined_file_count\":1,\"declined_files\":[{{\"path\":\"src/deep.rs\",\"reason\":\"{reason}\"}}]}},"
                ),
            ),
        ),
    ];
    for (name, summary, artifact) in &cases {
        let verdict = assess(&case, &observe(summary, "", Some(artifact)));
        if verdict.result != RowResult::MissingOrFalseCleanLimitation {
            return Err(format!("{name} classified {:?}", verdict.result));
        }
    }

    // Stderr cannot stand in for the structured decline.
    let loud = assess(
        &case,
        &observe(
            "{\"status\":\"complete\"}",
            "ripr: src/deep.rs: static limit rust_nesting_budget: estimated nesting depth 10001",
            Some(DECLINED_ARTIFACT),
        ),
    );
    if loud.result != RowResult::MissingOrFalseCleanLimitation {
        return Err(format!(
            "stderr over a bare summary classified {:?}",
            loud.result
        ));
    }

    // The count the row reports is the validated one, and the projection
    // carries the decline identity, reason and count from both surfaces.
    let good = assess(
        &case,
        &observe(DECLINED_SUMMARY, "", Some(DECLINED_ARTIFACT)),
    );
    if good.declined_files != 1 {
        return Err(format!("declined count {}", good.declined_files));
    }
    let projection = good.artifact_projection.unwrap_or_default();
    for needle in [
        "decline.summary=Some(1):src/deep.rs|",
        "decline.artifact=Some(1):src/deep.rs|",
        "rust_nesting_budget",
    ] {
        if !projection.contains(needle) {
            return Err(format!("projection lacks {needle}:\n{projection}"));
        }
    }
    let other_reason = DECLINED_ARTIFACT.replace(
        "estimated nesting depth 10001",
        "estimated nesting depth 20000",
    );
    let changed = assess(&case, &observe(DECLINED_SUMMARY, "", Some(&other_reason)));
    if changed.result != RowResult::MissingOrFalseCleanLimitation {
        return Err("a changed artifact reason must not pass".to_string());
    }

    // A supported row rejects the structured decline even with silent stderr.
    let control = case_named("rust-supported-control.pilot")?;
    let summary_only = assess(
        &control,
        &observe(DECLINED_SUMMARY, "", Some(COMPLETE_ARTIFACT)),
    );
    let artifact_only = assess(
        &control,
        &observe("{\"status\":\"complete\"}", "", Some(DECLINED_ARTIFACT)),
    );
    for (name, verdict) in [("summary", summary_only), ("artifact", artifact_only)] {
        if verdict.result != RowResult::SemanticFailure {
            return Err(format!(
                "{name}-only decline on a supported row classified {:?}",
                verdict.result
            ));
        }
    }
    Ok(())
}

#[test]
fn rust_check_requires_the_producer_failure_limitation_naming_the_declined_file() -> TestResult {
    let case = case_named("rust-parentheses-over-budget.check")?;
    let limitation = python_limitation(
        "",
        "1 Rust file(s) declined: src/deep.rs (rust_nesting_budget)",
        "producer_failure",
    );
    let good = check_json(&["src/lib.rs"], &limitation, false);
    let result = assess(&case, &observe(&good, "", None));
    if result.result != RowResult::PassedTypedLimitation {
        return Err(format!("good check classified {:?}", result.result));
    }

    // Before #9308 the decline was stderr-only and the run read complete.
    let clean = check_json(&["src/lib.rs"], "", true);
    let silent = assess(&case, &observe(&clean, "", None));
    if silent.result != RowResult::MissingOrFalseCleanLimitation {
        return Err(format!(
            "false-complete check classified {:?}",
            silent.result
        ));
    }

    let other_file = python_limitation(
        "",
        "1 Rust file(s) declined: src/other.rs (rust_nesting_budget)",
        "producer_failure",
    );
    let wrong = check_json(&["src/lib.rs"], &other_file, false);
    if assess(&case, &observe(&wrong, "", None)).result != RowResult::MissingOrFalseCleanLimitation
    {
        return Err("a limitation naming another file must not pass".to_string());
    }
    Ok(())
}

#[test]
fn glob_normalization_rows_pin_both_consumers_and_reject_opposite_results() -> TestResult {
    for (id, pattern, matches) in super::corpus::NORMALIZATION_CASES {
        glob_consumer_row_pins_literal(id, pattern, "src/lib.rs", matches)?;
    }
    Ok(())
}

#[test]
fn glob_boundary_rows_pin_both_consumers_and_reject_opposite_results() -> TestResult {
    for (id, pattern, changed, matches) in super::corpus::BOUNDARY_CASES {
        glob_consumer_row_pins_literal(id, pattern, changed, matches)?;
    }
    Ok(())
}

fn glob_consumer_row_pins_literal(
    id: &str,
    pattern: &str,
    changed: &str,
    matches: bool,
) -> TestResult {
    for (consumer, config_path, config_key) in [
        (
            "suppression",
            super::corpus::SUPPRESSION_POLICY_FILE,
            "path",
        ),
        ("generated", "ripr.toml", "generated_file_patterns"),
    ] {
        let case = case_named(&format!("glob-{consumer}-{id}"))?;
        if case.changed != changed || case.route != Route::Check {
            return Err(format!(
                "{} does not exercise the retained check path",
                case.id
            ));
        }
        let config = case
            .files
            .iter()
            .find(|(path, _)| path == config_path)
            .ok_or_else(|| format!("{} has no consumer config", case.id))?;
        let config: toml::Value =
            toml::from_str(std::str::from_utf8(&config.1).map_err(|error| error.to_string())?)
                .map_err(|error| error.to_string())?;
        let (configured, expected, matched, unmatched) = if consumer == "suppression" {
            (
                    config.get("suppressions").and_then(|value| value.get(0))
                        .and_then(|value| value.get(config_key)).and_then(toml::Value::as_str),
                    matches!(case.expect, Expect::GlobMatch),
                    serde_json::json!({
                        "findings": [{"canonical_gap": {"file": case.changed}, "suppressed": true, "suppressed_by": "qualification"}],
                        "suppression_policy": {"suppressed": 1}, "summary": {"suppressed_by_policy": 1},
                        "analysis_outcome": {"analysis_complete": true}
                    }).to_string(),
                    check_json(&[&case.changed], "", true),
                )
        } else {
            (
                config
                    .get("languages")
                    .and_then(|value| value.get("rust"))
                    .and_then(|value| value.get(config_key))
                    .and_then(|value| value.get(0))
                    .and_then(toml::Value::as_str),
                matches!(case.expect, Expect::GeneratedExcluded),
                check_json(
                    &[],
                    &python_limitation(
                        &case.changed,
                        "intentionally skipped",
                        "language_scope_unsupported",
                    ),
                    false,
                ),
                check_json(&[&case.changed], "", true),
            )
        };
        if configured != Some(pattern) || expected != matches {
            return Err(format!(
                "{} changed its literal pattern or expectation",
                case.id
            ));
        }
        let (good, wrong) = if matches {
            (&matched, &unmatched)
        } else {
            (&unmatched, &matched)
        };
        if !assess(&case, &observe(good, "", None)).result.is_pass()
            || assess(&case, &observe(wrong, "", None)).result.is_pass()
        {
            return Err(format!(
                "{} accepts the wrong consumer disposition",
                case.id
            ));
        }
    }
    Ok(())
}

#[test]
fn glob_rows_cannot_pass_by_suppressing_or_excluding_silently() -> TestResult {
    let nonmatch = case_named("glob-suppression-many-star-nonmatch")?;
    let visible = format!(
        "{{\"findings\":[{{\"canonical_gap\":{{\"file\":\"{}\"}}}}],\"suppression_policy\":{{\"suppressed\":0}},\"summary\":{{\"suppressed_by_policy\":0}},\"analysis_outcome\":{{\"analysis_complete\":true}}}}",
        nonmatch.changed
    );
    if assess(&nonmatch, &observe(&visible, "", None)).result != RowResult::PassedSupportedAnalysis
    {
        return Err("a visible finding after a nonmatch must pass".to_string());
    }
    let suppressed = visible.replace("\"suppressed\":0", "\"suppressed\":1");
    if assess(&nonmatch, &observe(&suppressed, "", None)).result != RowResult::SemanticFailure {
        return Err("a nonmatching pattern that suppressed must fail".to_string());
    }
    let partial = visible.replace("\"analysis_complete\":true", "\"analysis_complete\":false");
    if assess(&nonmatch, &observe(&partial, "", None)).result != RowResult::SemanticFailure {
        return Err("a nonmatch row with an incomplete analysis must fail".to_string());
    }
    let limited = visible.replace(
        "\"analysis_outcome\":{\"analysis_complete\":true}",
        &format!(
            "\"analysis_outcome\":{{\"analysis_complete\":true,\"outcome\":{{\"limitations\":[{{\"path\":\"{}\",\"bounded_detail\":\"declined\"}}]}}}}",
            nonmatch.changed
        ),
    );
    if assess(&nonmatch, &observe(&limited, "", None)).result != RowResult::SemanticFailure {
        return Err("a nonmatch row with a limitation on the changed file must fail".to_string());
    }

    let generated = case_named("glob-generated-many-star-nonmatch")?;
    let skipped = format!(
        "{{\"findings\":[],\"analysis_outcome\":{{\"analysis_complete\":false,\"outcome\":{{\"limitations\":[{{\"kind\":\"language_scope_unsupported\",\"bounded_detail\":\"1 generated or vendored Rust file(s) were intentionally skipped: {}\"}}]}}}}}}",
        generated.changed
    );
    if assess(&generated, &observe(&skipped, "", None)).result != RowResult::SemanticFailure {
        return Err("a nonmatching generated pattern that excluded the file must fail".to_string());
    }
    let excluded = case_named("glob-generated-star-in-segment")?;
    let silent = check_json(&[], "", true);
    if assess(&excluded, &observe(&silent, "", None)).result
        != RowResult::MissingOrFalseCleanLimitation
    {
        return Err("an exclusion with no disclosure must not pass".to_string());
    }
    Ok(())
}

#[test]
fn the_commit_in_a_version_line_binds_a_build_manifest() -> TestResult {
    use super::removal_builds::version_commit;
    if version_commit("ripr 0.11.0 (c7d6b397)") != Some("c7d6b397") {
        return Err("the commit in parentheses must be extracted".to_string());
    }
    if version_commit("ripr 0.11.0").is_some() || version_commit("ripr (").is_some() {
        return Err("a version without a commit binds nothing".to_string());
    }
    Ok(())
}

#[test]
fn the_candidate_manifest_reader_agrees_with_the_admitted_live_head_manifest() -> TestResult {
    use super::candidate_manifest::{candidate_sha, parse_candidate_sha};
    use crate::reports::release::candidate_harness::live_head::LiveHeadSnapshot;
    use crate::reports::release::candidate_harness::live_head::tests::Fixture;

    // The real #1609 DTO admits this manifest; the harness must read the same
    // commit from the same bytes, so a schema move cannot split the two.
    let fixture = Fixture::new()?;
    let approved = fixture.write()?;
    let admitted = LiveHeadSnapshot::admit(
        &fixture.root,
        "0.11.0",
        std::path::Path::new("manifest.json"),
        &approved,
    )?;
    let read = candidate_sha(&fixture.root.join("manifest.json"), &approved)?;
    if read != admitted.candidate_sha()? {
        return Err(format!(
            "harness read {read}, admitted manifest names {}",
            admitted.candidate_sha()?
        ));
    }

    // The committed template selects no candidate, so it must not satisfy the
    // harness's candidate binding.
    let template = include_str!("../../../docs/release-candidates/0.11.0-live-head-selection.json");
    if parse_candidate_sha(template).is_ok() {
        return Err("the unfilled template must not name a candidate".to_string());
    }
    Ok(())
}

#[test]
fn the_candidate_manifest_reader_takes_only_a_full_commit() -> TestResult {
    use super::candidate_manifest::parse_candidate_sha;
    let sha = "c7d6b397c5ea11d121800e32af890856f252d097";
    let good = format!("{{\"schema\":\"x\",\"candidate\":{{\"sha\":\"{sha}\",\"tree\":\"t\"}}}}");
    if parse_candidate_sha(&good)? != sha {
        return Err("a full commit must be read back".to_string());
    }
    for bad in [
        "{}",
        "{\"candidate\":{\"sha\":\"c7d6b397\"}}",
        "{\"candidate\":{\"sha\":\"zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz\"}}",
        "not json",
    ] {
        if parse_candidate_sha(bad).is_ok() {
            return Err(format!("`{bad}` must be refused"));
        }
    }
    Ok(())
}

#[test]
fn a_family_takes_one_removal_control_only() -> TestResult {
    let args: Vec<String> = [
        "--binary",
        "b",
        "--removal-control",
        "rust_nesting=a",
        "--removal-control",
        "rust_nesting=c",
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect();
    match super::command::parse_args(&args) {
        Err(error) if error.contains("given twice") => Ok(()),
        other => Err(format!(
            "a duplicate --removal-control must be refused, got {:?}",
            other.map(|_| "accepted")
        )),
    }
}

#[test]
fn a_malformed_selector_passes_only_as_a_policy_refusal() -> TestResult {
    let case = case_named("glob-suppression-empty-pattern-is-a-policy-error")?;
    let refused =
        "{\"analysis_scope\":{\"limitation\":\"suppression_policy_invalid\"},\"findings\":[]}";
    let mut exit_two = observe(refused, "", None);
    exit_two.exit_code = Some(2);
    if assess(&case, &exit_two).result != RowResult::PassedTypedLimitation {
        return Err("a refused policy at exit 2 must pass".to_string());
    }
    if assess(&case, &observe(refused, "", None)).result != RowResult::MissingOrFalseCleanLimitation
    {
        return Err("a policy refusal that exits 0 must not pass".to_string());
    }
    let clean = check_json(&["src/lib.rs"], "", true);
    if assess(&case, &observe(&clean, "", None)).result != RowResult::MissingOrFalseCleanLimitation
    {
        return Err("treating a malformed selector as a clean run must not pass".to_string());
    }
    Ok(())
}

#[test]
fn a_supported_row_must_report_a_complete_analysis_of_the_changed_file() -> TestResult {
    let case = case_named("python-supported-control.check")?;
    let incomplete = check_json(&["src/app.py"], "", false);
    if assess(&case, &observe(&incomplete, "", None)).result != RowResult::SemanticFailure {
        return Err("analysis_complete=false must not pass a supported row".to_string());
    }
    let naming = check_json(
        &["src/app.py"],
        &python_limitation(
            "src/app.py",
            "parse_budget: stub",
            "language_scope_unsupported",
        ),
        true,
    );
    if assess(&case, &observe(&naming, "", None)).result != RowResult::SemanticFailure {
        return Err("a limitation naming the changed file must not pass".to_string());
    }
    let excluded = case_named("glob-generated-star-in-segment")?;
    let complete = format!(
        "{{\"findings\":[],\"analysis_outcome\":{{\"analysis_complete\":true,\"outcome\":{{\"limitations\":[{{\"kind\":\"language_scope_unsupported\",\"bounded_detail\":\"1 generated file(s) were intentionally skipped: {}\"}}]}}}}}}",
        excluded.changed
    );
    if assess(&excluded, &observe(&complete, "", None))
        .result
        .is_pass()
    {
        return Err("an exclusion marked complete must not pass".to_string());
    }
    Ok(())
}

#[test]
fn a_nonzero_exit_distrusts_otherwise_correct_output() -> TestResult {
    let case = case_named("python-supported-control.check")?;
    let clean = check_json(&["src/app.py"], "", true);
    let mut crashed = observe(&clean, "", None);
    crashed.exit_code = Some(101);
    if assess(&case, &crashed).result != RowResult::SemanticFailure {
        return Err("valid JSON followed by exit 101 must not pass".to_string());
    }
    Ok(())
}

#[test]
fn pilot_declined_entry_must_name_the_hostile_file() -> TestResult {
    let case = case_named("rust-parentheses-over-budget.pilot")?;
    let other = DECLINED_SUMMARY.replace("src/deep.rs", "src/other.rs");
    let result = assess(&case, &observe(&other, "", Some(DECLINED_ARTIFACT)));
    if result.result != RowResult::MissingOrFalseCleanLimitation {
        return Err(format!(
            "declined entry for another file classified {:?}",
            result.result
        ));
    }
    Ok(())
}

#[test]
fn glob_and_generated_passing_branches_need_their_evidence() -> TestResult {
    let matched = case_named("glob-suppression-double-star-prefix")?;
    let ok = "{\"findings\":[{\"canonical_gap\":{\"file\":\"src/lib.rs\"},\"suppressed\":true,\"suppressed_by\":\"**/lib.rs\"}],\"suppression_policy\":{\"suppressed\":1},\"summary\":{\"suppressed_by_policy\":1}}";
    if assess(&matched, &observe(ok, "", None)).result != RowResult::PassedSupportedAnalysis {
        return Err("a suppressing match must pass".to_string());
    }
    let half = ok.replace("\"suppressed_by_policy\":1", "\"suppressed_by_policy\":0");
    if assess(&matched, &observe(&half, "", None)).result != RowResult::SemanticFailure {
        return Err("summary and policy counts must both show the suppression".to_string());
    }
    let unmarked = ok.replace(",\"suppressed\":true,\"suppressed_by\":\"**/lib.rs\"", "");
    if assess(&matched, &observe(&unmarked, "", None)).result != RowResult::WrongSubject {
        return Err("positive counters without a marked changed finding must fail".to_string());
    }

    let excluded = case_named("glob-generated-star-in-segment")?;
    let skipped = |findings: &str| {
        format!(
            "{{\"findings\":[{findings}],\"analysis_outcome\":{{\"analysis_complete\":false,\"outcome\":{{\"limitations\":[{{\"kind\":\"language_scope_unsupported\",\"bounded_detail\":\"1 generated file(s) were intentionally skipped: {}\"}}]}}}}}}",
            excluded.changed
        )
    };
    if assess(&excluded, &observe(&skipped(""), "", None)).result
        != RowResult::PassedTypedLimitation
    {
        return Err("a disclosed exclusion must pass".to_string());
    }
    let finding = format!(
        "{{\"canonical_gap\":{{\"file\":\"{}\"}}}}",
        excluded.changed
    );
    if assess(&excluded, &observe(&skipped(&finding), "", None)).result
        != RowResult::SemanticFailure
    {
        return Err("an excluded file that still has a finding must fail".to_string());
    }

    let refused = case_named("glob-suppression-empty-pattern-is-a-policy-error")?;
    let mut with_finding = observe(
        "{\"analysis_scope\":{\"limitation\":\"suppression_policy_invalid\"},\"findings\":[{}]}",
        "",
        None,
    );
    with_finding.exit_code = Some(2);
    if assess(&refused, &with_finding).result == RowResult::PassedTypedLimitation {
        return Err("a policy refusal that still reports findings must not pass".to_string());
    }
    Ok(())
}

fn row(id: &str, family: Family, result: RowResult) -> Row {
    Row {
        id: id.to_string(),
        family,
        role: Role::Discriminator,
        shape: "shape".to_string(),
        expected: "expected".to_string(),
        result,
        detail: "detail".to_string(),
        argv: vec!["check".to_string()],
        cwd: "<case-root>".to_string(),
        deadline_seconds: 60,
        termination: "exit_code 0".to_string(),
        limitation: None,
        inputs: Vec::new(),
        subjects: Subjects {
            workspace_files: 4,
            unchanged_outside_diff: 1,
            findings_reported: 1,
            findings_suppressed: 0,
            declined_files: 0,
        },
        stdout_sha256: "a".repeat(64),
        stderr_sha256: "b".repeat(64),
        artifact_sha256: None,
        cleanup: "removed".to_string(),
    }
}

fn control(id: &str, observed: Option<&str>, discriminated: bool) -> Control {
    Control {
        id: id.to_string(),
        kind: ControlKind::Removal,
        family: None,
        expected: "fails".to_string(),
        observed: observed.map(str::to_string),
        discriminated,
        detail: String::new(),
    }
}

fn options() -> Options {
    Options {
        binary: PathBuf::from("ripr"),
        out: PathBuf::from("out"),
        work: PathBuf::from("work"),
        expected_sha256: None,
        expected_version: None,
        expected_commit: None,
        families: Vec::new(),
        removal_controls: Vec::new(),
        removal_manifest: None,
        repeat: true,
        deadline: Duration::from_mins(1),
        allow_incomplete: false,
    }
}

fn all_family_rows(result: RowResult) -> Vec<Row> {
    Family::ALL
        .iter()
        .map(|family| row(&format!("row-{}", family.as_str()), *family, result))
        .collect()
}

fn cases_for_all_families() -> Vec<Case> {
    let mut seen = BTreeSet::new();
    all_cases()
        .into_iter()
        .filter(|case| seen.insert(case.family))
        .collect()
}

fn agg(
    rows: &[Row],
    cases: &[Case],
    controls: &[Control],
    cleanup: &str,
) -> (Aggregate, Vec<String>) {
    aggregate(
        rows,
        &family_counts(rows, cases),
        controls,
        &options(),
        cleanup,
    )
}

#[test]
fn aggregate_is_passed_only_when_everything_ran_and_discriminated() -> TestResult {
    let cases = cases_for_all_families();
    let rows = all_family_rows(RowResult::PassedSupportedAnalysis);
    let controls = vec![control("c", Some("process_abort"), true)];
    let (aggregate, reasons) = agg(&rows, &cases, &controls, "removed");
    if aggregate != Aggregate::Passed || !reasons.is_empty() {
        return Err(format!("expected passed, got {aggregate:?} {reasons:?}"));
    }

    // A missing control makes the packet incomplete, not green.
    let missing = vec![control("c", None, false)];
    let (aggregate, _) = agg(&rows, &cases, &missing, "removed");
    if aggregate != Aggregate::Incomplete {
        return Err(format!("missing control gave {aggregate:?}"));
    }

    // A control that ran and did not discriminate is a failure.
    let weak = vec![control("c", Some("passed_typed_limitation"), false)];
    let (aggregate, _) = agg(&rows, &cases, &weak, "removed");
    if aggregate != Aggregate::Failed {
        return Err(format!("non-discriminating control gave {aggregate:?}"));
    }

    // One failing row fails the packet even when every control is green.
    let mut failing = all_family_rows(RowResult::PassedSupportedAnalysis);
    failing[1].result = RowResult::NonterminalDeadline;
    let (aggregate, reasons) = agg(&failing, &cases, &controls, "removed");
    if aggregate != Aggregate::Failed
        || !reasons
            .iter()
            .any(|reason| reason.contains("nonterminal_deadline"))
    {
        return Err(format!("failing row gave {aggregate:?} {reasons:?}"));
    }

    // A watchdog kill is never a pass.
    if RowResult::NonterminalDeadline.is_pass() || RowResult::NotRun.is_pass() {
        return Err("only the two passing states may pass".to_string());
    }
    Ok(())
}

#[test]
fn zero_rows_or_an_unexecuted_family_cannot_aggregate_to_pass() -> TestResult {
    let cases = cases_for_all_families();
    let (aggregate, _) = agg(&[], &[], &[], "removed");
    if aggregate != Aggregate::Failed {
        return Err(format!("zero rows gave {aggregate:?}"));
    }
    let mut rows = all_family_rows(RowResult::PassedSupportedAnalysis);
    rows[0].result = RowResult::NotRun;
    let (aggregate, reasons) = agg(&rows, &cases, &[], "removed");
    if aggregate != Aggregate::Failed
        || !reasons
            .iter()
            .any(|reason| reason.contains("executed zero rows"))
    {
        return Err(format!("unexecuted family gave {aggregate:?} {reasons:?}"));
    }
    let (aggregate, _) = agg(
        &all_family_rows(RowResult::PassedSupportedAnalysis),
        &cases,
        &[],
        "retained (busy)",
    );
    if aggregate != Aggregate::Failed {
        return Err(format!("failed cleanup gave {aggregate:?}"));
    }
    Ok(())
}

fn packet(rows: Vec<Row>, elapsed_ms: u128, path: &str) -> Result<Packet, String> {
    use super::model::{BinaryIdentity, CORPUS_SCHEMA, HostIdentity, Observation, SCHEMA};
    let mut packet = Packet {
        schema: SCHEMA,
        corpus_schema: CORPUS_SCHEMA,
        binary: BinaryIdentity {
            path: path.to_string(),
            bytes: 10,
            sha256: "c".repeat(64),
            reported_version: "ripr 0.0.0".to_string(),
            path_resolution: "absolute".to_string(),
        },
        host: HostIdentity {
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            family: "unix".to_string(),
        },
        environment_boundary: vec!["boundary".to_string()],
        families: Vec::new(),
        rows,
        controls: vec![control("removal-x", Some("process_abort"), true)],
        aggregate: Aggregate::Passed,
        aggregate_reasons: Vec::new(),
        non_claims: vec!["claim".to_string()],
        digest: String::new(),
        observations: vec![Observation {
            id: "row-rust_nesting".to_string(),
            elapsed_ms,
        }],
    };
    packet.digest = packet_digest(&packet)?;
    Ok(packet)
}

#[test]
fn packet_digest_ignores_timing_and_host_path_but_not_semantic_state() -> TestResult {
    let rows = all_family_rows(RowResult::PassedSupportedAnalysis);
    let fast = packet(rows.clone(), 5, "/a/ripr")?;
    let slow = packet(rows.clone(), 50_000, "/b/other/ripr")?;
    if fast.digest != slow.digest {
        return Err("timing or binary location moved the semantic digest".to_string());
    }
    let mut changed = rows;
    changed[0].result = RowResult::PassedTypedLimitation;
    let different = packet(changed, 5, "/a/ripr")?;
    if different.digest == fast.digest {
        return Err("a changed row state did not move the digest".to_string());
    }
    Ok(())
}

#[test]
fn json_and_markdown_agree_on_every_row_state_and_the_aggregate() -> TestResult {
    let mut rows = all_family_rows(RowResult::PassedSupportedAnalysis);
    rows[2].result = RowResult::ProcessAbort;
    let mut packet = packet(rows, 1, "/a/ripr")?;
    packet.aggregate = Aggregate::Failed;
    let json = render_json(&packet)?;
    let markdown = render_markdown(&packet);
    let value: serde_json::Value =
        serde_json::from_str(&json).map_err(|error| format!("packet JSON invalid: {error}"))?;
    let json_rows = value["rows"].as_array().ok_or("rows is not an array")?;
    for json_row in json_rows {
        let id = json_row["id"].as_str().ok_or("row id")?;
        let result = json_row["result"].as_str().ok_or("row result")?;
        let line = markdown
            .lines()
            .find(|line| line.contains(&format!("`{id}`")))
            .ok_or_else(|| format!("markdown lacks row {id}"))?;
        if !line.contains(result) {
            return Err(format!("markdown row {id} does not say {result}"));
        }
    }
    if value["aggregate"].as_str() != Some("failed") || !markdown.contains("Aggregate: **failed**")
    {
        return Err("aggregate disagrees between projections".to_string());
    }
    if !markdown.contains(&packet.digest)
        || value["digest"].as_str() != Some(packet.digest.as_str())
    {
        return Err("digest disagrees between projections".to_string());
    }
    Ok(())
}

#[test]
fn arguments_require_a_binary_and_reject_unknown_flags() -> TestResult {
    let args = |items: &[&str]| {
        items
            .iter()
            .map(|item| (*item).to_string())
            .collect::<Vec<_>>()
    };
    if parse_args(&[]).is_ok() {
        return Err("missing --binary must be refused".to_string());
    }
    if parse_args(&args(&["--binary", "x", "--nope", "1"])).is_ok() {
        return Err("unknown flag must be refused".to_string());
    }
    if parse_args(&args(&["--binary", "x", "--family", "nope"])).is_ok() {
        return Err("unknown family must be refused".to_string());
    }
    if parse_args(&args(&[
        "--binary",
        "x",
        "--removal-control",
        "rust_nesting",
    ]))
    .is_ok()
    {
        return Err("a removal control needs <family>=<binary>".to_string());
    }
    let parsed = parse_args(&args(&[
        "--binary",
        "x",
        "--family",
        "python_nesting",
        "--removal-control",
        "python_nesting=/tmp/old",
        "--no-repeat",
    ]))?;
    if parsed.families != vec![Family::PythonNesting]
        || parsed.removal_controls.len() != 1
        || parsed.repeat
    {
        return Err("flags were not parsed".to_string());
    }
    Ok(())
}

#[cfg(unix)]
mod unix_stubs {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn scratch(name: &str) -> Result<PathBuf, String> {
        let root = std::env::temp_dir().join(format!(
            "ripr-termination-test-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).map_err(|error| format!("mkdir: {error}"))?;
        fs::canonicalize(&root).map_err(|error| format!("canonicalize: {error}"))
    }

    fn stub(root: &std::path::Path, script: &str) -> Result<PathBuf, String> {
        let path = root.join("ripr");
        fs::write(&path, script).map_err(|error| format!("write stub: {error}"))?;
        let mut permissions = fs::metadata(&path)
            .map_err(|error| format!("stat stub: {error}"))?
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&path, permissions).map_err(|error| format!("chmod stub: {error}"))?;
        Ok(path)
    }

    fn stub_options(root: &std::path::Path, binary: PathBuf) -> Options {
        Options {
            binary,
            out: root.join("out"),
            work: root.join("work"),
            expected_sha256: None,
            expected_version: None,
            expected_commit: None,
            families: vec![Family::PythonNesting],
            removal_controls: Vec::new(),
            removal_manifest: None,
            repeat: false,
            deadline: Duration::from_secs(5),
            allow_incomplete: false,
        }
    }

    #[test]
    fn a_stub_that_answers_clean_to_everything_cannot_earn_a_pass() -> TestResult {
        let root = scratch("clean")?;
        let binary = stub(
            &root,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'ripr 0.0.0 (stub)'; exit 0; fi\necho '{\"findings\":[{\"canonical_gap\":{\"file\":\"src/app.py\"}}],\"analysis_outcome\":{\"analysis_complete\":true,\"outcome\":{\"limitations\":[]}}}'\n",
        )?;
        let packet = build_packet(&stub_options(&root, binary))?;
        let _ = fs::remove_dir_all(&root);
        if packet.aggregate != Aggregate::Failed {
            return Err(format!("stub earned {:?}", packet.aggregate));
        }
        let false_clean = packet
            .rows
            .iter()
            .filter(|row| row.result == RowResult::MissingOrFalseCleanLimitation)
            .count();
        if false_clean == 0 {
            return Err("no over-budget row recognized the missing limitation".to_string());
        }
        if packet.rows.iter().any(|row| row.cleanup != "removed") {
            return Err("a row retained its workspace".to_string());
        }
        Ok(())
    }

    #[test]
    fn an_aborting_stub_is_a_process_abort_row_and_the_work_root_is_removed() -> TestResult {
        let root = scratch("abort")?;
        // #19660: a core-dump handler on a loaded runner (apport,
        // systemd-coredump) can hold the dying stub past a 5 s deadline, so
        // the rows read `nonterminal_deadline`. The stub turns its own core
        // dump off, and the deadline is generous: it only bounds a stuck
        // run, since an abort ends the row at once.
        let binary = stub(
            &root,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'ripr 0.0.0 (stub)'; exit 0; fi\nulimit -c 0 2>/dev/null\nkill -ABRT $$\n",
        )?;
        let mut options = stub_options(&root, binary);
        options.deadline = Duration::from_secs(60);
        let packet = build_packet(&options)?;
        let leftover = root
            .join("work")
            .read_dir()
            .map(|mut entries| entries.next().is_some());
        let _ = fs::remove_dir_all(&root);
        let other: Vec<String> = packet
            .rows
            .iter()
            .filter(|row| row.result != RowResult::ProcessAbort)
            .map(|row| format!("{:?} ({})", row.result, row.detail))
            .collect();
        if !other.is_empty() {
            return Err(format!(
                "every row of an aborting binary must be process_abort: {other:?}"
            ));
        }
        if packet.aggregate != Aggregate::Failed {
            return Err(format!("aborting binary earned {:?}", packet.aggregate));
        }
        if leftover.unwrap_or(false) {
            return Err("the owned work root was not removed".to_string());
        }
        Ok(())
    }

    #[test]
    fn a_hanging_stub_is_a_deadline_row_not_a_pass() -> TestResult {
        let root = scratch("hang")?;
        let binary = stub(
            &root,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'ripr 0.0.0 (stub)'; exit 0; fi\nsleep 600\n",
        )?;
        let mut options = stub_options(&root, binary);
        options.deadline = Duration::from_secs(1);
        let packet = build_packet(&options)?;
        let _ = fs::remove_dir_all(&root);
        if packet
            .rows
            .iter()
            .any(|row| row.result != RowResult::NonterminalDeadline)
        {
            return Err("every row of a hanging binary must be nonterminal_deadline".to_string());
        }
        Ok(())
    }

    #[test]
    fn a_flooding_stub_is_an_instrument_failure_naming_the_stream() -> TestResult {
        let root = scratch("flood")?;
        let binary = stub(
            &root,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'ripr 0.0.0 (stub)'; exit 0; fi\nhead -c 20000000 /dev/zero\n",
        )?;
        let options = stub_options(&root, binary);
        let packet = build_packet(&options)?;
        let _ = fs::remove_dir_all(&root);
        if packet.rows.is_empty()
            || packet.rows.iter().any(|row| {
                row.result != RowResult::InstrumentFailure
                    || !row.detail.contains("stdout exceeds its")
            })
        {
            return Err(
                "every row of a stdout-flooding binary must be an instrument failure".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn a_binary_with_the_wrong_digest_is_refused_before_any_row_runs() -> TestResult {
        let root = scratch("digest")?;
        let binary = stub(
            &root,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'ripr 0.0.0 (stub)'; exit 0; fi\n",
        )?;
        let mut options = stub_options(&root, binary);
        options.expected_sha256 = Some("0".repeat(64));
        let refused = build_packet(&options);
        let ran_anything = root.join("work").exists();
        let _ = fs::remove_dir_all(&root);
        match refused {
            Err(message)
                if message.contains("does not match --expected-sha256") && !ran_anything =>
            {
                Ok(())
            }
            other => Err(format!("wrong digest was not refused up front: {other:?}")),
        }
    }

    #[test]
    fn execution_controls_discriminate_on_the_real_launch_path() -> TestResult {
        let root = scratch("execution")?;
        let controls =
            super::super::execution_controls::execution_controls(&root.join("w"), &all_cases());
        let _ = fs::remove_dir_all(&root);
        let ids: Vec<&str> = controls.iter().map(|control| control.id.as_str()).collect();
        if ids
            != [
                "execution-scrubbed-path",
                "execution-owned-cwd",
                "execution-decoy-repository",
                "execution-stale-artifact",
                "execution-snapshot-isolation",
                "execution-cleanup-failure",
            ]
        {
            return Err(format!("unexpected execution controls: {ids:?}"));
        }
        for control in &controls {
            if !control.discriminated {
                return Err(format!(
                    "{} did not discriminate: {:?} {}",
                    control.id, control.observed, control.detail
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn a_manifest_may_only_vouch_for_the_repairs_the_tool_builds() -> TestResult {
        use super::super::removal_builds::{finish_for_test, load_manifest};
        let root = scratch("manifest")?;
        let write = |name: &str, family: &str, digest: &str| -> Result<PathBuf, String> {
            let path = root.join(name);
            let text = format!(
                "{{\"schema\":\"ripr.termination_removal_builds.v1\",\"source_commit\":\"abc\",\"controls\":[{{\"id\":\"rust-nesting-refusal-off\",\"families\":[\"{family}\"],\"binary\":\"b\",\"sha256\":\"s\",\"edits_sha256\":\"{digest}\"}}]}}"
            );
            fs::write(&path, text).map_err(|error| format!("write: {error}"))?;
            Ok(path)
        };
        let digest = super::super::removal_builds::rust_nesting_digest();
        let good = load_manifest(&write("good.json", "rust_nesting", &digest)?);
        let wrong_family = load_manifest(&write("family.json", "python_nesting", &digest)?);
        let wrong_digest = load_manifest(&write("digest.json", "rust_nesting", "0")?);
        let _ = fs::remove_dir_all(&root);
        if good.is_err() {
            return Err("a manifest the tool could have written must load".to_string());
        }
        if wrong_family.is_ok() || wrong_digest.is_ok() {
            return Err("a mislabeled family or edit digest must be refused".to_string());
        }
        let kept = finish_for_test(true, true);
        let retained = finish_for_test(true, false);
        let both = finish_for_test(false, false);
        if kept.is_err()
            || !retained.is_err_and(|error| error.contains("could not be removed"))
            || !both
                .is_err_and(|error| error.contains("build failed") && error.contains("retained"))
        {
            return Err(
                "a retained worktree must fail the run without hiding a build error".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn a_manifest_bound_control_needs_the_recorded_bytes_and_commit() -> TestResult {
        use super::super::controls::Binding;
        let root = scratch("bound")?;
        let dir = root.join("abort");
        fs::create_dir_all(&dir).map_err(|error| format!("mkdir: {error}"))?;
        let aborting = stub(
            &dir,
            "#!/bin/sh\n[ \"$1\" = \"--version\" ] && { echo ripr-test 1 \\(abc123\\); exit 0; }\nkill -ABRT $$\n",
        )?;
        let sha = crate::blind_journey::sha256_hex(
            &fs::read(&aborting).map_err(|error| format!("read: {error}"))?,
        );
        let cases: Vec<Case> = all_cases()
            .into_iter()
            .filter(|case| case.family == Family::PythonNesting)
            .collect();
        let bind = |expected: &str, commit: &str| Binding {
            family: Family::PythonNesting,
            id: "python-parse-budget-off".to_string(),
            expected_sha256: expected.to_string(),
            edits_sha256: "e".repeat(64),
            source_commit: commit.to_string(),
        };
        let run = |name: &str, binding: Binding| {
            super::super::controls::removal_controls(
                &root.join(name),
                &cases,
                &[(Family::PythonNesting, aborting.clone())],
                &[binding],
                &"c".repeat(64),
                "ripr-test 1 (abc123)",
                Duration::from_secs(10),
            )
        };
        let good = run("good", bind(&sha, "abc123"));
        let wrong_bytes = run("bytes", bind(&"0".repeat(64), "abc123"));
        let wrong_commit = run("commit", bind(&sha, "def456"));
        let _ = fs::remove_dir_all(&root);
        if !good[0].discriminated || !good[0].detail.contains("manifest-bound") {
            return Err(format!(
                "a bound abort must discriminate: {:?}",
                good[0].detail
            ));
        }
        if wrong_bytes[0].discriminated
            || wrong_bytes[0].observed.as_deref() != Some("manifest_sha_mismatch")
        {
            return Err("bytes the manifest did not record must not count".to_string());
        }
        if wrong_commit[0].discriminated
            || wrong_commit[0].observed.as_deref() != Some("source_commit_mismatch")
        {
            return Err("a manifest from another commit must not count".to_string());
        }
        Ok(())
    }

    #[test]
    fn removal_controls_need_a_failing_and_different_binary() -> TestResult {
        let root = scratch("removal")?;
        let candidate = stub(
            &root,
            "#!/bin/sh\n[ \"$1\" = \"--version\" ] && echo ripr-test 1\nexit 0\n",
        )?;
        let candidate_sha = crate::blind_journey::sha256_hex(
            &fs::read(&candidate).map_err(|error| format!("read: {error}"))?,
        );
        let cases: Vec<Case> = all_cases()
            .into_iter()
            .filter(|case| case.family == Family::PythonNesting)
            .collect();
        let deadline = Duration::from_secs(10);

        // Byte-identical to the candidate: never a control.
        let same = super::super::controls::removal_controls(
            &root.join("w1"),
            &cases,
            &[(Family::PythonNesting, candidate.clone())],
            &[],
            &candidate_sha,
            "ripr-test 1",
            deadline,
        );
        // An aborting binary is a valid removal control.
        let aborting_dir = root.join("abort");
        fs::create_dir_all(&aborting_dir).map_err(|error| format!("mkdir: {error}"))?;
        let aborting = stub(
            &aborting_dir,
            "#!/bin/sh\n[ \"$1\" = \"--version\" ] && { echo ripr-test 1; exit 0; }\nkill -ABRT $$\n",
        )?;
        let unrelated_dir = root.join("unrelated");
        fs::create_dir_all(&unrelated_dir).map_err(|error| format!("mkdir: {error}"))?;
        let unrelated = stub(&unrelated_dir, "#!/bin/sh\nkill -ABRT $$\n")?;
        let abort = super::super::controls::removal_controls(
            &root.join("w2"),
            &cases,
            &[(Family::PythonNesting, aborting)],
            &[],
            &candidate_sha,
            "ripr-test 1",
            deadline,
        );
        // An unrelated aborting executable is not a build of the candidate.
        let foreign = super::super::controls::removal_controls(
            &root.join("w4"),
            &cases,
            &[(Family::PythonNesting, unrelated)],
            &[],
            &candidate_sha,
            "ripr-test 1",
            deadline,
        );
        // A binary that passes every row proves nothing.
        let none = super::super::controls::removal_controls(
            &root.join("w3"),
            &cases,
            &[],
            &[],
            &candidate_sha,
            "ripr-test 1",
            deadline,
        );
        let _ = fs::remove_dir_all(&root);
        if same[0].discriminated || same[0].observed.as_deref() != Some("same_binary_as_candidate")
        {
            return Err("an identical binary must not discriminate".to_string());
        }
        if !abort[0].discriminated {
            return Err(format!(
                "aborting control did not discriminate: {:?}",
                abort[0]
            ));
        }
        if foreign[0].discriminated {
            return Err("an unrelated aborting executable must not discriminate".to_string());
        }
        if none[0].observed.is_some() || none[0].discriminated {
            return Err("a missing control must read as not run".to_string());
        }
        Ok(())
    }

    #[test]
    fn ps_geometry_is_scoped_and_unexplained_results_refuse() -> Result<(), String> {
        let root = scratch("ps-state")?;
        // The fixture checks the actual probe argv and environment before
        // producing the same exit/status pairs as ps on Unix.
        let ps = stub(
            &root,
            r#"#!/bin/sh
[ "$COLUMNS/$LINES" = "80/24" ] && [ "$1/$2/$3" = "-o/stat=/-p" ] || exit 2
case "$4" in
  1) exit 1 ;;
  2) echo 'Z+' ;;
  3) echo 'S' ;;
  4) echo 'unexplained warning' >&2; exit 1 ;;
  5) echo 'Z'; echo 'unexplained warning' >&2 ;;
  *) exit 2 ;;
esac
"#,
        )?;
        let results = [
            (1, true),
            (2, true),
            (3, false),
            (4, false),
            (5, false),
            (6, false),
        ]
        .into_iter()
        .find(|(pid, stopped)| {
            super::super::controls::ps_confirms_child_stopped(&ps, *pid) != *stopped
        });
        fs::remove_dir_all(root).map_err(|error| format!("clean ps fixture: {error}"))?;
        if let Some((pid, _)) = results {
            return Err(format!(
                "unexpected liveness observation for fixture pid {pid}"
            ));
        }
        Ok(())
    }

    #[test]
    fn instrument_controls_discriminate_every_failure_state() -> TestResult {
        let root = scratch("instrument")?;
        let controls = super::super::controls::instrument_controls(&root, &all_cases());
        let _ = fs::remove_dir_all(&root);
        let mut observed = BTreeSet::new();
        for control in &controls {
            if !control.discriminated {
                return Err(format!(
                    "{} did not discriminate: {}",
                    control.id, control.detail
                ));
            }
            observed.insert(control.observed.clone().unwrap_or_default());
        }
        for state in [
            "process_abort",
            "nonterminal_deadline",
            "missing_or_false_clean_limitation",
            "wrong_subject",
            "semantic_failure",
            "instrument_failure",
        ] {
            if !observed.contains(state) {
                return Err(format!("no instrument control reached {state}"));
            }
        }
        Ok(())
    }
}

#[test]
fn the_child_never_inherits_a_variable_that_redirects_git() {
    // The parent environment cannot be set here (`unsafe` is forbidden), so this
    // pins what `launch` hands the runner to remove, whatever the caller exports.
    let removed = super::exec::removed_env();
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        assert!(
            removed.iter().any(|removed| removed == name),
            "{name} must be removed from every child"
        );
    }
}

#[test]
fn the_termination_consumer_binds_runtime_produced_manifest_bytes() -> TestResult {
    use crate::reports::release::candidate_harness::live_head::tests::Fixture;
    let fixture = Fixture::new()?;
    fixture.write()?;
    let args = [
        "release-manifest-proposal",
        "--controller-root",
        fixture.root.to_str().ok_or("non-UTF-8 fixture")?,
        "--version",
        "0.11.0",
        "--input",
        "manifest.json",
        "--out",
        "proposal",
    ];
    crate::dispatch::execute(crate::XtaskCommand::parse(
        args.into_iter().map(String::from),
    ))?;
    let produced = fixture.root.join("proposal/manifest.json");
    let accepted =
        crate::blind_journey::sha256_hex(&std::fs::read(&produced).map_err(|e| e.to_string())?);
    let path = produced.to_str().ok_or("non-UTF-8 proposal")?;
    let sha = "a".repeat(40);
    let with = |digest: &str, commit: Option<&str>| -> Vec<String> {
        let mut args: Vec<String> = [
            "--binary",
            "unexecuted",
            "--candidate-manifest",
            path,
            "--candidate-manifest-sha256",
            digest,
        ]
        .into_iter()
        .map(String::from)
        .collect();
        if let Some(commit) = commit {
            args.extend(["--expected-commit".to_string(), commit.to_string()]);
        }
        args
    };

    // The accepted digest alone binds the produced bytes and supplies the
    // commit; no --expected-commit is needed.
    let options = super::command::parse_args(&with(&accepted, None))?;
    assert_eq!(options.expected_commit.as_deref(), Some(sha.as_str()));
    let options = super::command::parse_args(&with(&accepted.to_ascii_uppercase(), Some(&sha)))?;
    assert_eq!(options.expected_commit.as_deref(), Some(sha.as_str()));
    match super::command::parse_args(&with(&accepted, Some(&"f".repeat(40)))) {
        Err(error) if error.contains("disagrees with the candidate manifest") => {}
        other => {
            return Err(format!(
                "explicit commit disagreement must refuse: {:?}",
                other.err()
            ));
        }
    }

    // Edited bytes are refused even when they still parse and name a commit,
    // and even without --expected-commit to catch them (#10251).
    let original = std::fs::read_to_string(&produced).map_err(|e| e.to_string())?;
    let edited = original.replacen(&sha, &"b".repeat(40), 1);
    if edited == original {
        return Err("fixture must name the candidate sha to edit".to_string());
    }
    std::fs::write(&produced, edited).map_err(|e| e.to_string())?;
    match super::command::parse_args(&with(&accepted, None)) {
        Err(error) if error.contains("not the accepted --candidate-manifest-sha256") => {}
        other => {
            return Err(format!(
                "edited manifest bytes must be refused: {:?}",
                other.err()
            ));
        }
    }
    // This proves runtime producer/consumer wiring only. The synthetic owner
    // packets grant no final-main, protected-ref or native #1609 acceptance.
    Ok(())
}

#[test]
fn the_candidate_manifest_and_its_accepted_digest_travel_together() -> TestResult {
    let to_args = |items: &[&str]| -> Vec<String> {
        let mut args = vec!["--binary".to_string(), "unexecuted".to_string()];
        args.extend(items.iter().map(|item| item.to_string()));
        args
    };
    match super::command::parse_args(&to_args(&["--candidate-manifest", "manifest.json"])) {
        Err(error) if error.contains("requires --candidate-manifest-sha256") => {}
        other => {
            return Err(format!(
                "a manifest without a digest must refuse: {:?}",
                other.err()
            ));
        }
    }
    let digest = "a".repeat(64);
    match super::command::parse_args(&to_args(&["--candidate-manifest-sha256", &digest])) {
        Err(error) if error.starts_with("--candidate-manifest-sha256 requires") => {}
        other => {
            return Err(format!(
                "a digest without a manifest must refuse: {:?}",
                other.err()
            ));
        }
    }
    match super::command::parse_args(&to_args(&[
        "--candidate-manifest",
        "manifest.json",
        "--candidate-manifest-sha256",
        "abc",
    ])) {
        Err(error) if error.contains("is not a 64-character SHA-256") => {}
        other => return Err(format!("a short digest must refuse: {:?}", other.err())),
    }
    for flag in ["--candidate-manifest", "--candidate-manifest-sha256"] {
        let value = if flag == "--candidate-manifest" {
            "manifest.json"
        } else {
            digest.as_str()
        };
        match super::command::parse_args(&to_args(&[flag, value, flag, value])) {
            Err(error) if error == format!("{flag} was given twice") => {}
            other => return Err(format!("a repeated {flag} must refuse: {:?}", other.err())),
        }
    }
    Ok(())
}
