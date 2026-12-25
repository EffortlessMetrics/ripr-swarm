//! First-test guidance for a preview language whose workspace holds no tests.
//!
//! The ordinary `no_static_path` wording sends the reader to the existing
//! tests, because one may run the change through a route ripr does not trace.
//! In a project without tests there is nothing to inspect, so the finding asks
//! for a first test instead. Rust owns the same rule beside its own index
//! (`NO_INDEXED_RUST_TESTS_NEXT_STEP`).

use crate::domain::{ExposureClass, Finding};

/// Text that shows a source file belongs to a test suite whose layout ripr
/// does not index. One mention is enough to keep the ordinary wording.
const TEST_LIBRARY_MARKERS: &[&str] = &[
    "unittest",
    "pytest",
    "doctest",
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
];

/// Whether any of the project's own sources may hold a test ripr did not index.
pub(super) fn sources_may_hold_tests<'a>(sources: impl IntoIterator<Item = &'a str>) -> bool {
    sources.into_iter().any(|source| {
        TEST_LIBRARY_MARKERS
            .iter()
            .any(|marker| source.contains(marker))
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

#[cfg(test)]
mod tests {
    use super::sources_may_hold_tests;

    #[test]
    fn a_source_that_names_a_test_library_may_hold_tests() {
        assert!(sources_may_hold_tests([
            "x = 1\n",
            "import unittest\nclass Fee(unittest.TestCase): ...\n",
        ]));
        assert!(sources_may_hold_tests(["import test from 'node:test';\n"]));
    }

    #[test]
    fn plain_production_sources_hold_no_tests() {
        assert!(!sources_may_hold_tests([
            "def fee(amount):\n    return 5\n",
            "export const fee = 5;\n",
        ]));
    }
}
