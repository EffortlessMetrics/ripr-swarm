//! Caller-supplied focused test result for a repair attempt (#13203 slice B).
//!
//! ripr does not run tests (ADR 0022 keeps execution outside ripr).
//! The Go preview requires a separately prepared test occurrence and validates
//! its structured Go events through the same record and recovery path.
//! The caller runs the focused test and hands the libtest events to the after
//! phase inside a small envelope. This module only validates and normalizes
//! that claim: it must be well formed, bound to the attempt id and the
//! repository HEAD the after phase evaluates, name the attempt's selected test
//! file, and contain at least one test that ran (`ok` or `failed`) and that is
//! an executable test defined in that file (or, for an inline proposal, inside
//! the governed module). Failures the file does not explain are refused.
//! Anything refused records nothing.
//!
//! Reported completion is checked too: a test reporting both `ok` and `failed`,
//! a `started` test with no terminal event, and unclosed or mismatched suites
//! are refused. The retained record is the normalized record, not the caller's
//! bytes. It states what was checked and what was not: ripr did not observe the
//! run. Whether a result is required to finish is decided by the caller of
//! this module: only an attempt that follows a new-test proposal needs one.

pub(crate) mod edit_coverage;
#[cfg(feature = "lang-go")]
pub(crate) mod go;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const FOCUSED_RUN_SCHEMA_VERSION: &str = "0.1";
const GO_RUN_SCHEMA_VERSION: &str = "0.2";
pub(crate) const FOCUSED_RUN_INPUT_KIND: &str = "focused_test_result";
pub(crate) const FOCUSED_RUN_RECORD_KIND: &str = "focused_test_run_record";
pub(crate) const FOCUSED_RUN_ARTIFACT_FILE: &str = "focused-test-result.json";
/// Hard cap on events read from a caller result, so a hostile file cannot
/// make validation unbounded.
const MAX_EVENTS: usize = 200_000;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FocusedRunInput {
    schema_version: String,
    kind: String,
    attempt_id: String,
    head: String,
    /// The test file the focused run executed (`cargo test --test <stem>` for
    /// an integration file, or the production file for an inline module).
    test_file: String,
    /// Libtest JSON events, one object per element.
    libtest_events: Vec<Value>,
}

/// Check completion obligations explicitly reported by the caller. Terminal-only
/// claims remain supported; suite framing and progress events cannot be truncated.
fn validate_reported_completion(events: &[Value]) -> Result<(), String> {
    let refuse = || {
        "the focused result is not complete or has contradictory libtest summaries; pass the complete focused test events with `--test-result FILE`".to_string()
    };
    let mut announced = None;
    let mut framed = false;
    let mut pending = BTreeSet::new();
    let mut outcomes = BTreeMap::new();
    for value in events {
        let object = value.as_object().ok_or_else(refuse)?;
        let kind = object
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(refuse)?;
        let event = object.get("event").and_then(Value::as_str).unwrap_or("");
        if kind == "suite" {
            let number = |key: &str| object.get(key).and_then(Value::as_u64).ok_or_else(refuse);
            if event == "started" {
                if announced.is_some() || !pending.is_empty() || (!framed && !outcomes.is_empty()) {
                    return Err(refuse());
                }
                announced = Some(number("test_count")?);
                framed = true;
                outcomes.clear();
            } else {
                let count = announced.take().ok_or_else(refuse)?;
                if !pending.is_empty() {
                    return Err(refuse());
                }
                let mut total = 0u64;
                for (field, outcome) in [
                    ("passed", "ok"),
                    ("failed", "failed"),
                    ("ignored", "ignored"),
                    ("measured", "bench"),
                ] {
                    let reported = number(field)?;
                    if reported
                        != outcomes.values().filter(|found| **found == outcome).count() as u64
                    {
                        return Err(refuse());
                    }
                    total = total.checked_add(reported).ok_or_else(refuse)?;
                }
                number("filtered_out")?;
                if total != count || (event == "ok") != (number("failed")? == 0) {
                    return Err(refuse());
                }
                outcomes.clear();
            }
            continue;
        }
        if framed && announced.is_none() {
            return Err(refuse());
        }
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(refuse)?;
        let outcome = if kind == "bench" {
            for field in ["median", "deviation"] {
                if object
                    .get(field)
                    .and_then(Value::as_f64)
                    .is_none_or(|n| !n.is_finite() || n < 0.0)
                {
                    return Err(refuse());
                }
            }
            "bench"
        } else {
            event
        };
        if matches!(outcome, "started" | "timeout") {
            if outcomes.contains_key(name) {
                return Err(refuse());
            }
            pending.insert(name);
        } else {
            pending.remove(name);
            if outcomes
                .insert(name, outcome)
                .is_some_and(|previous| previous != outcome)
            {
                return Err(refuse());
            }
        }
    }
    if announced.is_some() || !pending.is_empty() {
        return Err(refuse());
    }
    Ok(())
}

/// What the attempt authority knows and the caller's claim must match.
pub(crate) struct FocusedRunScope<'a> {
    pub(crate) attempt_id: &'a str,
    /// The repository HEAD the after phase evaluates.
    pub(crate) head: &'a str,
    /// The attempt's selected test file (the proposal's file for a proposal).
    pub(crate) file: &'a str,
    /// Current text of that file, for membership of the ran tests.
    pub(crate) file_source: &'a str,
    /// The governed inline module name when the target is an inline module.
    pub(crate) inline_module: Option<&'a str>,
    /// That file's text when the attempt began, when it is recoverable
    /// exactly (#16311); `None` reads the edited-test coverage as unknown.
    pub(crate) baseline_source: Option<&'a str>,
    #[cfg(feature = "lang-go")]
    pub(crate) go: Option<go::Attempt<'a>>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct FocusedRunRecord {
    schema_version: &'static str,
    kind: &'static str,
    attempt_id: String,
    head: String,
    file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    module: Option<String>,
    /// Unique tests that ran in the file or module, sorted.
    ran_tests: Vec<String>,
    passed: usize,
    failed: usize,
    /// Tests that ran but are not defined in the file or module; not counted.
    uncounted_ran: usize,
    /// Whether a ran test is one the attempt's edit added or changed
    /// (#16311): `covered`, `not_covered` or `unknown`.
    edited_test: &'static str,
    #[cfg(feature = "lang-go")]
    #[serde(skip_serializing_if = "Option::is_none")]
    go: Option<go::Evidence>,
    claim: &'static str,
}

impl FocusedRunRecord {
    pub(crate) fn failed_count(&self) -> usize {
        self.failed
    }

    pub(crate) fn counted(&self) -> usize {
        self.ran_tests.len()
    }

    pub(crate) fn render(&self) -> Result<Vec<u8>, String> {
        let mut bytes = serde_json::to_vec_pretty(self)
            .map_err(|error| format!("serialize focused test run record failed: {error}; rerun `ripr agent repair --phase after --test-result FILE`"))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// The counts status and the finish summary report for this record
    /// (#14079): the same reading `read_retained_focused_run` gives back
    /// from the retained text.
    pub(crate) fn reported(&self) -> crate::output::agent_receipt::ReportedTestRun {
        crate::output::agent_receipt::ReportedTestRun {
            file: self.file.clone(),
            ran: self.counted(),
            passed: self.passed,
            failed: self.failed,
            edited_test: Some(self.edited_test),
        }
    }

    pub(crate) fn summary(&self) -> String {
        format!(
            "{} test(s) ran in `{}` ({} passed, {} failed)",
            self.counted(),
            self.file,
            self.passed,
            self.failed
        )
    }
}

/// Read back a retained focused run record for status (#14079). The record
/// is the canonical text the finish committed for `attempt_id`; a record of
/// another schema, kind or attempt, or one whose counts do not parse, reads
/// as absent, so status never reports a run it cannot attribute.
pub(crate) fn read_retained_focused_run(
    record: &str,
    attempt_id: &str,
) -> Option<crate::output::agent_receipt::ReportedTestRun> {
    let value: Value = serde_json::from_str(record).ok()?;
    let text = |key: &str| value.get(key).and_then(Value::as_str);
    let count = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|count| usize::try_from(count).ok())
    };
    let go_record = text("schema_version") == Some(GO_RUN_SCHEMA_VERSION)
        && text("file")?.ends_with("_test.go")
        && value.pointer("/go/language")?.as_str()? == "go"
        && value.pointer("/go/runner")?.as_str()? == "go_test_json"
        && count("passed")? == 1
        && count("failed")? == 0
        && value.get("ran_tests")?.as_array()?.len() == 1
        && text("edited_test") == Some("covered");
    if !(go_record
        || (text("schema_version") == Some(FOCUSED_RUN_SCHEMA_VERSION)
            && value.get("go").is_none()))
        || text("kind") != Some(FOCUSED_RUN_RECORD_KIND)
        || text("attempt_id") != Some(attempt_id)
    {
        return None;
    }
    Some(crate::output::agent_receipt::ReportedTestRun {
        file: text("file")?.to_string(),
        ran: value.get("ran_tests").and_then(Value::as_array)?.len(),
        passed: count("passed")?,
        failed: count("failed")?,
        // A record from before #16311 carries no coverage reading.
        edited_test: text("edited_test")
            .and_then(edit_coverage::EditedTestCoverage::parse)
            .map(edit_coverage::EditedTestCoverage::as_str),
    })
}

/// Whether a supplied focused-run record makes the same claim as the pending
/// record an interrupted finish retained. Equal bytes match. A pending record
/// written before #16311 carries no `edited_test` reading, which is derived
/// from the same inputs, so it matches a supplied record that differs only by
/// that reading; every other field must still be equal.
pub(crate) fn same_focused_claim(supplied: &str, pending: &str) -> bool {
    if supplied == pending {
        return true;
    }
    let (Ok(mut supplied), Ok(pending)) = (
        serde_json::from_str::<Value>(supplied),
        serde_json::from_str::<Value>(pending),
    ) else {
        return false;
    };
    if pending.get("edited_test").is_some() || supplied.get("go").is_some() {
        return false;
    }
    match supplied.as_object_mut() {
        Some(object) => {
            object.remove("edited_test");
        }
        None => return false,
    }
    supplied == pending
}

/// Validate a caller-supplied focused result against the attempt's scope.
/// Every refusal names the cause and the recovery; nothing is recorded.
pub(crate) fn validate_focused_run(
    raw: &[u8],
    scope: &FocusedRunScope<'_>,
) -> Result<FocusedRunRecord, String> {
    #[cfg(feature = "lang-go")]
    if scope.file.ends_with("_test.go") {
        return go::validate(raw, scope);
    }
    if !scope.file.ends_with(".rs") {
        return Err(format!(
            "the focused test result is accepted for Rust test files only, but this attempt's selected test file is `{}`; rerun `ripr agent repair --phase after` without `--test-result` and run its tests yourself",
            scope.file
        ));
    }
    let input: FocusedRunInput = serde_json::from_slice(raw).map_err(|error| {
        format!(
            "the focused test result is not a valid `{FOCUSED_RUN_INPUT_KIND}` document ({error}); expected schema_version, kind, attempt_id, head, test_file and libtest_events; rebuild the result and pass it with `--test-result FILE`"
        )
    })?;
    if input.schema_version != FOCUSED_RUN_SCHEMA_VERSION || input.kind != FOCUSED_RUN_INPUT_KIND {
        return Err(format!(
            "the focused test result must be schema_version `{FOCUSED_RUN_SCHEMA_VERSION}` kind `{FOCUSED_RUN_INPUT_KIND}`; got `{}` / `{}`; pass a result with those fields using `--test-result FILE`",
            input.schema_version, input.kind
        ));
    }
    if input.attempt_id != scope.attempt_id {
        return Err(format!(
            "the focused test result is bound to attempt `{}`, not this attempt `{}`; run the focused test for this attempt and rebuild the result",
            input.attempt_id, scope.attempt_id
        ));
    }
    if input.head != scope.head {
        return Err(format!(
            "the focused test result is bound to HEAD {}, but the after phase evaluates HEAD {}; rerun the focused test at the current HEAD",
            input.head, scope.head
        ));
    }
    if input.test_file != scope.file {
        return Err(format!(
            "the focused test result ran `{}`, but this attempt's selected test file is `{}`; run that file's tests and pass the events with `--test-result FILE`",
            input.test_file, scope.file
        ));
    }
    if input.libtest_events.len() > MAX_EVENTS {
        return Err(format!(
            "the focused test result carries more than {MAX_EVENTS} events; run only the focused test and pass its events with `--test-result FILE`"
        ));
    }

    let defined = executable_test_names(scope.file, scope.file_source)?;
    let name_scope = name_scope(scope)?;
    let mut ran_in_scope = BTreeSet::new();
    let mut failed_in_scope = BTreeSet::new();
    let mut uncounted = BTreeSet::new();
    let mut unattributed_failed = BTreeSet::new();
    for (index, event) in input.libtest_events.iter().enumerate() {
        let object = event.as_object().ok_or_else(|| {
            format!("libtest_events[{index}] is not a JSON object; pass libtest JSON event objects from `cargo test -- --format json -Z unstable-options`")
        })?;
        let kind = object
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("libtest_events[{index}] has no string `type`; pass libtest JSON event objects from `cargo test -- --format json -Z unstable-options`"))?;
        if kind != "test" {
            // Suite and bench events carry no per-test outcome.
            match kind {
                "suite" => {
                    let outcome = object.get("event").and_then(Value::as_str);
                    if !matches!(outcome, Some("started" | "ok" | "failed")) {
                        return Err(format!(
                            "libtest_events[{index}] has an invalid suite event; pass libtest JSON events from the focused test"
                        ));
                    }
                    continue;
                }
                "bench" => {
                    if object
                        .get("name")
                        .and_then(Value::as_str)
                        .is_none_or(str::is_empty)
                    {
                        return Err(format!(
                            "libtest_events[{index}] has no bench name; pass libtest JSON events from the focused test"
                        ));
                    }
                    continue;
                }
                _ => {
                    return Err(format!(
                        "libtest_events[{index}] has unknown type `{kind}`; pass libtest JSON events from the focused test"
                    ));
                }
            }
        }
        let outcome = object
            .get("event")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("libtest_events[{index}] (test) has no string `event`; pass libtest JSON event objects from `cargo test -- --format json -Z unstable-options`"))?;
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| format!("libtest_events[{index}] (test) has no `name`; pass libtest JSON event objects from `cargo test -- --format json -Z unstable-options`"))?;
        match outcome {
            "started" | "ignored" | "timeout" => {}
            "ok" | "failed" => {
                if name_is_in_scope(name, &defined, &name_scope) {
                    ran_in_scope.insert(name.to_string());
                    if outcome == "failed" {
                        failed_in_scope.insert(name.to_string());
                    }
                } else {
                    uncounted.insert(name.to_string());
                    if outcome == "failed" {
                        unattributed_failed.insert(name.to_string());
                    }
                }
            }
            other => {
                return Err(format!(
                    "libtest_events[{index}] has unknown test event `{other}`; expected started, ok, failed, ignored or timeout; pass the events from `cargo test -- --format json -Z unstable-options`"
                ));
            }
        }
    }
    if ran_in_scope.is_empty() {
        let place = match scope.inline_module {
            Some(module) => format!("the `{module}` module of `{}`", scope.file),
            None => format!("`{}`", scope.file),
        };
        return Err(format!(
            "no test ran in {place}: the result is not counted; run the focused test (for example `cargo test --test <stem>` or `cargo test <module>::`) and pass its libtest JSON events"
        ));
    }
    validate_reported_completion(&input.libtest_events)?;
    if !unattributed_failed.is_empty() {
        let names: Vec<&str> = unattributed_failed.iter().map(String::as_str).collect();
        return Err(format!(
            "the caller-reported result has failed test(s) not defined in `{}`: {}; fix them or rerun only the focused test and pass its events with `--test-result FILE`",
            scope.file,
            names.join(", ")
        ));
    }
    let failed = failed_in_scope.len();
    let ran_tests: Vec<String> = ran_in_scope.into_iter().collect();
    let edited = scope
        .baseline_source
        .and_then(|before| edit_coverage::edited_tests(scope.file, before, scope.file_source));
    // The coverage reading attributes each counted test exactly as the gate
    // above counted it, so a declared test target outside `tests/` reads the
    // same as a conventional one.
    let ran_internal: Vec<&str> = ran_tests
        .iter()
        .filter_map(|name| file_internal_name(name, &name_scope))
        .collect();
    let edited_test = edit_coverage::coverage(edited.as_ref(), &ran_internal).as_str();
    Ok(FocusedRunRecord {
        schema_version: FOCUSED_RUN_SCHEMA_VERSION,
        kind: FOCUSED_RUN_RECORD_KIND,
        attempt_id: scope.attempt_id.to_string(),
        head: scope.head.to_string(),
        file: scope.file.to_string(),
        module: scope.inline_module.map(str::to_string),
        passed: ran_tests.len() - failed,
        failed,
        uncounted_ran: uncounted.len(),
        edited_test,
        #[cfg(feature = "lang-go")]
        go: None,
        ran_tests,
        claim: "caller-supplied; ripr checked shape, attempt and HEAD binding, file membership, per-test outcomes and reported completion; ripr did not run or observe the tests",
    })
}

/// The libtest path prefix a test inside `file`'s inline module `module` must
/// carry: the file's own module path, then the module. `None` when the file's
/// module path cannot be derived (a bin target, a non-`src` file, a nested
/// `tests/` file); nothing is then counted rather than guessed. A `#[path]`
/// module is not detectable from the file alone and stays a caller's claim.
fn inline_scope_path(file: &str, module: &str) -> Option<Vec<String>> {
    let mut path = file_module_path(file)?;
    path.push(module.to_string());
    Some(path)
}

/// The module path `file` itself contributes to a libtest name: empty for a
/// crate root or an integration-test file, `a::b` for `src/a/b.rs`. `None`
/// when it cannot be derived from the file alone.
fn file_module_path(file: &str) -> Option<Vec<String>> {
    let parts: Vec<&str> = file.split('/').collect();
    let mut path: Vec<String> = Vec::new();
    if let Some(at) = parts.iter().position(|part| *part == "src") {
        let rest = &parts[at + 1..];
        let (last, dirs) = rest.split_last()?;
        if dirs.first() == Some(&"bin") {
            return None;
        }
        let stem = last.strip_suffix(".rs")?;
        path.extend(dirs.iter().map(|dir| dir.to_string()));
        if !(dirs.is_empty() && (stem == "lib" || stem == "main")) && stem != "mod" {
            path.push(stem.to_string());
        }
    } else {
        // An integration-test binary's crate root: `tests/<name>.rs`.
        match parts.as_slice() {
            [.., "tests", last] if last.ends_with(".rs") => {}
            _ => return None,
        }
    }
    Some(path)
}

/// A libtest name with the file's own module path removed: the
/// file-internal path `analysis::executable_test_function_names` reports
/// (`tests::adds`). `None` when the name does not carry that prefix.
fn file_internal_path<'a>(name: &'a str, file_prefix: &str) -> Option<&'a str> {
    if file_prefix.is_empty() {
        Some(name)
    } else {
        name.strip_prefix(file_prefix)
            .and_then(|rest| rest.strip_prefix("::"))
    }
}

enum NameScope {
    /// Integration file: the test's function name is the only attribution.
    AnyPath,
    /// Inline module: the libtest path must start with this prefix.
    Prefix(Vec<String>),
    /// Inline module whose path cannot be derived: nothing counts.
    Nothing,
}

fn name_scope(scope: &FocusedRunScope<'_>) -> Result<NameScope, String> {
    match scope.inline_module {
        None => Ok(NameScope::AnyPath),
        Some(module) => {
            let region = crate::edit_cage::inline_test_region::observe_inline_test_region(
                scope.file_source, module,
            ).map_err(|error| format!("cannot identify the governed inline test module `{module}`: {error:?}; fix the selected file to retain one governed module, then rerun the after phase"))?;
            Ok(match inline_scope_path(scope.file, &region.module_path) {
                Some(prefix) => NameScope::Prefix(prefix),
                None => NameScope::Nothing,
            })
        }
    }
}

/// The file-internal name `analysis::executable_test_function_names` reports
/// for a counted libtest name, under the attribution `name_is_in_scope` used.
fn file_internal_name<'a>(name: &'a str, scope: &NameScope) -> Option<&'a str> {
    match scope {
        NameScope::AnyPath => Some(name),
        NameScope::Prefix(prefix) => {
            let (_, file_parts) = prefix.split_last()?;
            file_internal_path(name, &file_parts.join("::"))
        }
        NameScope::Nothing => None,
    }
}

fn name_is_in_scope(name: &str, defined: &BTreeSet<String>, scope: &NameScope) -> bool {
    match scope {
        NameScope::Prefix(prefix) => {
            // The full suffix includes every in-file module, including the
            // governed module. Compare the event to that parser-owned path.
            let Some((module, file_parts)) = prefix.split_last() else {
                return false;
            };
            let file_prefix = file_parts.join("::");
            file_internal_path(name, &file_prefix).is_some_and(|path| {
                path.strip_prefix(module)
                    .is_some_and(|rest| rest.starts_with("::"))
                    && defined.contains(path)
            })
        }
        NameScope::AnyPath => defined.contains(name),
        NameScope::Nothing => false,
    }
}

/// The flag a proposal attempt's printed after-phase command carries (#16164):
/// `FILE` is a placeholder the caller replaces with the focused result it
/// produced, the same placeholder the refusal recovery names.
pub(crate) const PROPOSAL_FOCUSED_RESULT_FLAG: &str = " --test-result FILE";

/// How a caller produces `FILE` for [`PROPOSAL_FOCUSED_RESULT_FLAG`]. One
/// source for the up-front requirement (start, status, continue) and the
/// gate's missing-result refusal, so the two cannot drift apart (#16164).
/// Libtest JSON output is unstable, so the run needs a nightly toolchain, and
/// it must select the proposed file's own package and target: from a
/// workspace root a bare `cargo test` runs only the default members.
const PROPOSAL_FOCUSED_RESULT_HOW_TO: &str = "run the new test on a nightly toolchain, selecting its package and target (`cargo +nightly test -p PACKAGE --test TARGET -- -Z unstable-options --format json`, or `--lib` in place of `--test TARGET` for an inline test), and pass its events with `--test-result FILE`";

/// The shape of `FILE`, named once so the requirement says how to build it.
const PROPOSAL_FOCUSED_RESULT_FILE_SHAPE: &str = "FILE is a JSON document saved outside the checkout with schema_version `0.1`, kind `focused_test_result`, attempt_id, head, test_file and libtest_events";

/// The requirement a new-test proposal attempt must meet to finish, stated for
/// `subject` (an attempt id in backticks, or "this attempt").
///
/// `resolved_run` is the command resolved for the proposed file's own package
/// and target (#16186, from `app::test_stub::focused_result_run_command`),
/// with the proposed file exactly as the result's `test_file` must spell it.
/// When present it replaces the generic placeholder form; `None` (an inline
/// test, an unresolved target, or a surface without the proposed file) keeps
/// the generic guidance.
pub(crate) fn proposal_focused_result_requirement(
    subject: &str,
    resolved_run: Option<(&str, &str)>,
) -> String {
    match resolved_run {
        Some((command, test_file)) => format!(
            "{subject} follows a new-test proposal, so finishing needs a focused test result; run the new test file's target on a nightly toolchain (`{command}`) and pass its events with `--test-result FILE`. {PROPOSAL_FOCUSED_RESULT_FILE_SHAPE}; its test_file is `{test_file}`"
        ),
        None => format!(
            "{subject} follows a new-test proposal, so finishing needs a focused test result; {PROPOSAL_FOCUSED_RESULT_HOW_TO}. {PROPOSAL_FOCUSED_RESULT_FILE_SHAPE}"
        ),
    }
}

/// The full-proof finish gate for an attempt that follows a new-test proposal
/// (#13203 slice C): a finish needs a recorded focused result with at least one
/// counted test and no failed test. The result's attribution stays the
/// caller's claim; a failed test counts as having run, so it is refused here.
pub(crate) fn require_passing_run(
    record: Option<&FocusedRunRecord>,
    attempt_id: &str,
    baseline: Option<&ProposalBaseline>,
) -> Result<(), String> {
    let Some(record) = record else {
        return Err(proposal_focused_result_requirement(
            &format!("attempt `{attempt_id}`"),
            None,
        ));
    };
    if record.counted() == 0 {
        return Err(format!(
            "attempt `{attempt_id}` has a focused test result with no counted test; run the new test and pass its events with `--test-result FILE`"
        ));
    }
    if record.failed_count() > 0 {
        return Err(format!(
            "the focused test result reports {} failed test(s) for attempt `{attempt_id}`; fix the test or the code, rerun it and pass the new events with `--test-result FILE`",
            record.failed_count()
        ));
    }
    require_new_test(&record.ran_tests, attempt_id, baseline)
}

/// The selected file's tests when an inline-proposal attempt began: the input
/// of the inline-proposal gate, which must not credit a test that already
/// existed.
#[derive(Debug)]
pub(crate) struct ProposalBaseline {
    /// The module path the file contributes to libtest names; `None` when it
    /// cannot be derived, and then no ran test is credited as new.
    file_prefix: Option<String>,
    /// File-internal test paths (`tests::adds`).
    tests: BTreeSet<String>,
}

/// Test names defined by the selected file when the attempt began.
pub(crate) fn baseline_test_names(file: &str, source: &str) -> Result<ProposalBaseline, String> {
    Ok(ProposalBaseline {
        file_prefix: file_module_path(file).map(|parts| parts.join("::")),
        tests: executable_test_names(file, source)?,
    })
}

/// An inline proposal adds a test to a file that already holds tests, so a
/// passing run must include a test the baseline did not define. A ran name is
/// new only when, with the file's module path removed, its file-internal path
/// is not a baseline path; a name whose path cannot be derived is not new.
fn require_new_test(
    ran: &[String],
    attempt_id: &str,
    baseline: Option<&ProposalBaseline>,
) -> Result<(), String> {
    let Some(baseline) = baseline else {
        return Ok(());
    };
    let is_new = |name: &str| {
        baseline.file_prefix.as_deref().is_some_and(|prefix| {
            file_internal_path(name, prefix).is_some_and(|path| !baseline.tests.contains(path))
        })
    };
    if !ran.iter().any(|name| is_new(name)) {
        return Err(format!(
            "attempt `{attempt_id}` follows an inline new-test proposal, but every counted test already existed in the file when the attempt began; run the newly added test and pass its events with `--test-result FILE`"
        ));
    }
    Ok(())
}

/// Apply C's gate to a normalized claim committed by an older B producer.
/// This checks the retained claim's outcome; it does not attest execution.
pub(crate) fn require_passing_recorded_run(
    raw: &str,
    attempt_id: &str,
    baseline: Option<&ProposalBaseline>,
) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Outcome {
        schema_version: String,
        kind: String,
        attempt_id: String,
        ran_tests: Vec<String>,
        passed: usize,
        failed: usize,
    }
    let outcome: Outcome = serde_json::from_str(raw).map_err(|error| {
        format!("the retained focused result cannot be read: {error}; inspect the retained attempt")
    })?;
    if outcome.schema_version != FOCUSED_RUN_SCHEMA_VERSION
        || outcome.kind != FOCUSED_RUN_RECORD_KIND
        || outcome.attempt_id != attempt_id
        || outcome.ran_tests.is_empty()
        || outcome.failed != 0
        || outcome.passed != outcome.ran_tests.len()
    {
        return Err("the retained focused result is not a counted passing run; inspect the retained attempt and start a new attempt".to_string());
    }
    require_new_test(&outcome.ran_tests, attempt_id, baseline)
}

fn executable_test_names(file: &str, source: &str) -> Result<BTreeSet<String>, String> {
    crate::analysis::executable_test_function_names(std::path::Path::new(file), source)
        .map_err(|error| format!("read the test functions of `{file}` failed: {error}; fix the file so it parses, then rerun `ripr agent repair --phase after --test-result FILE`"))
}

#[cfg(test)]
mod tests;
