//! RIPR-SPEC-0090 / #15051: how the all-no-path closing note counts related
//! tests that have no call path to the changed code.

use crate::app::CheckOutput;
use crate::domain::{Finding, NO_INDEXED_RUST_TESTS_NEXT_STEP, RelatedTestMiss};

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

#[cfg(test)]
mod tests;
