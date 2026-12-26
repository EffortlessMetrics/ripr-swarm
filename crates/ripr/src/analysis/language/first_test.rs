//! First-test guidance for a preview language whose workspace holds no tests.
//!
//! The ordinary `no_static_path` wording sends the reader to the existing
//! tests, because one may run the change through a route ripr does not trace.
//! In a project without tests there is nothing to inspect, so the finding asks
//! for a first test instead. Rust owns the same rule beside its own index
//! (`NO_INDEXED_RUST_TESTS_NEXT_STEP`).

use crate::analysis::diff::ChangedFile;
use crate::domain::{ExposureClass, Finding};

/// Text that shows a source file belongs to a test suite whose layout ripr
/// does not index. One mention is enough to keep the ordinary wording. Short
/// package names carry their quotes, so that `tapestry` is not read as `tape`.
const TEST_LIBRARY_MARKERS: &[&str] = &[
    "unittest",
    "pytest",
    "doctest",
    "from nose",
    "import nose",
    // A module another `python_files` pattern collects.
    "def test_",
    "hypothesis",
    "from behave",
    "vitest",
    "jest",
    "mocha",
    "jasmine",
    "playwright",
    "cypress",
    "node:test",
    "node:assert",
    "bun:test",
    "Deno.test",
    "'tape'",
    "\"tape\"",
    "'tap'",
    "\"tap\"",
    "'ava'",
    "\"ava\"",
    "'uvu'",
    "\"uvu\"",
    "qunit",
    "QUnit",
    "'chai'",
    "\"chai\"",
    "'assert'",
    "\"assert\"",
    "'assert/strict'",
    "\"assert/strict\"",
    "power-assert",
    "fast-check",
    "cucumber",
];

/// Forms of a test block that only a test runner offers.
const TEST_BLOCK_VARIANTS: &[&str] = &[
    "describe.each(",
    "describe.only(",
    "describe.skip(",
    "it.each(",
    "it.only(",
    "it.skip(",
    "test.each(",
    "test.only(",
    "test.skip(",
];

/// Whether any of the project's own sources may hold a test ripr did not index.
pub(super) fn sources_may_hold_tests<'a>(sources: impl IntoIterator<Item = &'a str>) -> bool {
    sources.into_iter().any(|source| {
        TEST_LIBRARY_MARKERS
            .iter()
            .any(|marker| source.contains(marker))
            // Jest and Vitest globals, in a file another `testMatch` collects.
            || (source.contains("expect(")
                && ["describe(", "it(", "test("]
                    .iter()
                    .any(|block| source.contains(block)))
            // A titled block of any other runner (`test('adds', ...)`).
            || ["describe(", "it(", "test("]
                .iter()
                .any(|block| opens_titled_block(source, block))
            || TEST_BLOCK_VARIANTS
                .iter()
                .any(|block| source.contains(block))
    })
}

/// Whether `source` calls `block` with a string first, as a call of its own:
/// `emit('x')` and `pattern.test('x')` are none.
fn opens_titled_block(source: &str, block: &str) -> bool {
    source.match_indices(block).any(|(at, _)| {
        let own_name = !source.get(..at).is_some_and(|before| {
            before.ends_with(|last: char| last.is_alphanumeric() || "_$.".contains(last))
        });
        own_name
            && source
                .get(at + block.len()..)
                .is_some_and(|rest| rest.starts_with(['"', '\'', '`']))
    })
}

/// One language's wording: the ordinary phrases it replaces and the sentence
/// that says no test exists.
pub(super) struct FirstTestWording {
    /// Opening of the Missing line that only a plain unlinked owner gets.
    pub(super) missing_prefix: &'static str,
    /// The part of the Next step that asks for a look at existing tests.
    pub(super) inspect: &'static str,
    pub(super) no_tests: &'static str,
}

/// How every plain unlinked Next step names what no test calls.
const UNLINKED: &str = "no statically linked test calls ";

/// Rewrites every plain unlinked finding to ask for a first test. The caller
/// has established that it read the whole workspace and found no test in it.
/// A finding whose Missing line or Next step has another reason keeps both.
/// A rewritten finding also gets the old line its line replaced, so that the
/// report can tell which comparison the edit changed.
pub(super) fn ask_for_first_test(
    findings: &mut [Finding],
    wording: &FirstTestWording,
    changed_files: &[ChangedFile],
) {
    for finding in findings {
        if finding.class != ExposureClass::NoStaticPath || finding.static_limit_kind.is_some() {
            continue;
        }
        let Some(step) = finding
            .recommended_next_step
            .as_deref()
            .filter(|step| step.contains(UNLINKED) && step.contains(wording.inspect))
        else {
            continue;
        };
        let next = step
            .replacen(
                UNLINKED,
                &format!("{}, so none calls ", wording.no_tests),
                1,
            )
            .replacen(wording.inspect, "", 1);
        let Some(missing) = finding
            .missing
            .iter_mut()
            .find(|line| line.starts_with(wording.missing_prefix))
        else {
            continue;
        };
        *missing = format!("{}.", wording.no_tests);
        finding.recommended_next_step = Some(next);
        if finding.probe.before.is_none() {
            let location = &finding.probe.location;
            finding.probe.before = changed_files
                .iter()
                .find(|changed| changed.path == location.file)
                .and_then(|changed| {
                    let counterparts = changed.aligned_counterparts();
                    let replaced = counterparts.get(&location.line)?;
                    Some(replaced.text.clone())
                });
        }
    }
}

#[cfg(test)]
mod tests;
