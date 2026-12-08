//! RIPR-SPEC-0090 / #15051: how the all-no-path closing note counts related
//! tests that have no call path to the changed code.

use crate::app::CheckOutput;
use crate::domain::RelatedTestMiss;

/// Whether every retained related-test row explicitly lacks a call path.
pub(super) fn all_rows_lack_call_path(output: &CheckOutput) -> bool {
    output
        .findings
        .iter()
        .flat_map(|finding| &finding.related_tests)
        .all(|test| test.miss == Some(RelatedTestMiss::NoCallPath))
}

#[cfg(test)]
mod tests;
