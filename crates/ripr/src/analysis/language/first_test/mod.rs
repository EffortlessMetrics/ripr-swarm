//! First-test guidance for a preview language whose workspace holds no tests.
//!
//! The ordinary `no_static_path` wording sends the reader to the existing
//! tests, because one may run the change through a route ripr does not trace.
//! In a project without tests there is nothing to inspect, so the finding asks
//! for a first test instead. Rust owns the same rule beside its own index
//! (`NO_INDEXED_RUST_TESTS_NEXT_STEP`).

mod admission;
#[cfg(feature = "lang-python")]
mod pytest_hints;
mod workspace;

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
    "ubqtest",
    "@japa/runner",
    "qunit",
    "QUnit",
    "'chai'",
    "\"chai\"",
    "'assert'",
    "\"assert\"",
];

/// Whether one source text may hold a test ripr did not index.
pub(in crate::analysis::language) fn source_text_may_hold_tests(source: &str) -> bool {
    TEST_LIBRARY_MARKERS
        .iter()
        .any(|marker| source.contains(marker))
        // Jest and Vitest globals, in a file another `testMatch` collects.
        || (source.contains("expect(")
            && ["describe(", "it(", "test("]
                .iter()
                .any(|block| source.contains(block)))
}

/// Python-only signals that pytest may collect tests ripr did not index.
#[cfg(feature = "lang-python")]
pub(in crate::analysis::language) fn python_source_may_hold_unindexed_tests(source: &str) -> bool {
    source_text_may_hold_tests(source)
        || source
            .lines()
            .any(|line| line.trim_start().starts_with(">>> "))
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
pub(super) fn ask_for_first_test(findings: &mut [Finding], wording: &FirstTestWording) {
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
    }
}

#[cfg(feature = "lang-python")]
pub(in crate::analysis::language) use admission::python_workspace_admits_no_tests_message;
#[cfg(feature = "lang-typescript")]
pub(in crate::analysis::language) use admission::typescript_workspace_admits_no_tests_message;
#[cfg(feature = "lang-python")]
pub(in crate::analysis::language) use workspace::{
    PythonWorkspaceWalkStats, note_python_pruned_directory, note_python_symlink,
};

#[cfg(test)]
mod tests;
