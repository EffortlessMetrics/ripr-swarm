//! RIPR-SPEC-0090 / #15051: how the all-no-path closing note counts related
//! tests that have no call path to the changed code.

use crate::app::CheckOutput;
use crate::domain::{
    Finding, NO_INDEXED_RUST_TESTS_NEXT_STEP, NO_PYTHON_TESTS, NO_TYPESCRIPT_TESTS, RelatedTestMiss,
};
use std::path::Path;

/// What a finding says about a project that has no tests for its language.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct FirstTest {
    /// The language to name in "write a first ... test".
    pub(super) language: &'static str,
    /// The sentence that says ripr found no tests, without its full stop.
    pub(super) no_tests: &'static str,
}

/// The first test this finding asks for, from the Next step its producer wrote.
pub(super) fn first_test(finding: &Finding) -> Option<FirstTest> {
    let step = finding.recommended_next_step.as_deref()?;
    let (language, no_tests) = if step == NO_INDEXED_RUST_TESTS_NEXT_STEP {
        ("Rust", "ripr found no Rust tests in the analyzed workspace")
    } else if step.contains(NO_PYTHON_TESTS) {
        ("Python", NO_PYTHON_TESTS)
    } else if step.contains(NO_TYPESCRIPT_TESTS) {
        ("TypeScript or JavaScript", NO_TYPESCRIPT_TESTS)
    } else {
        return None;
    };
    Some(FirstTest { language, no_tests })
}

/// The one first test every finding asks for, when they all ask for the same.
pub(super) fn shared_first_test(findings: &[Finding]) -> Option<FirstTest> {
    let shared = first_test(findings.first()?)?;
    findings
        .iter()
        .all(|finding| first_test(finding) == Some(shared))
        .then_some(shared)
}

/// Whether every retained related-test row explicitly lacks a call path.
pub(super) fn all_rows_lack_call_path(output: &CheckOutput) -> bool {
    output
        .findings
        .iter()
        .flat_map(|finding| &finding.related_tests)
        .all(|test| test.miss == Some(RelatedTestMiss::NoCallPath))
}

/// #20826: a run on one package of a Cargo workspace did not read the others,
/// where a test of this change may be. Empty for every other root.
pub(super) fn unread_workspace_packages(root: &Path) -> String {
    let Some(workspace) = crate::analysis::enclosing_workspace(root) else {
        return String::new();
    };
    let shown = crate::output::path::human_path(&workspace);
    format!(
        " This run read one package of a Cargo workspace; to read them all, rerun with `--root {}`.",
        super::escape_terminal_display(&crate::agent::loop_commands::shell_arg(&shown))
    )
}

#[cfg(test)]
mod tests;
