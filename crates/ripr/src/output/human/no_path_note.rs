//! RIPR-SPEC-0090 / #15051: how the all-no-path closing note counts related
//! tests that have no call path to the changed code.

use crate::app::CheckOutput;
use crate::domain::{Finding, NO_INDEXED_RUST_TESTS_NEXT_STEP, RelatedTestMiss};
use std::path::Path;

pub(super) fn offers_first_rust_test(finding: &Finding) -> bool {
    finding.recommended_next_step.as_deref() == Some(NO_INDEXED_RUST_TESTS_NEXT_STEP)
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
