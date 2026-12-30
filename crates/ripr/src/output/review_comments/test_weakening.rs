//! The warning for a change that edits only tests and takes assertions out of
//! them (#21179).

use crate::analysis::WeakenedTest;
use crate::output::path::display_path;

/// First words of the warning. The gate finds it in saved guidance by them.
const WEAKENED_TESTS: &str = "weakened_tests";

/// Tests named in the warning; the rest are counted.
const MAX_NAMED: usize = 5;

/// Whether a guidance warning is the one [`warning`] writes.
pub(crate) fn is_weakened_tests_warning(message: &str) -> bool {
    message
        .strip_prefix(WEAKENED_TESTS)
        .is_some_and(|rest| rest.starts_with(':'))
}

pub(super) fn warning(tests: &[WeakenedTest]) -> Option<String> {
    if tests.is_empty() {
        return None;
    }
    let mut named = tests
        .iter()
        .take(MAX_NAMED)
        .map(|test| {
            let plural = if test.lost_assertions == 1 { "" } else { "s" };
            format!(
                "`{}` in {} ({} assertion{plural})",
                test.name,
                display_path(&test.file),
                test.lost_assertions
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let more = tests.len().saturating_sub(MAX_NAMED);
    if more > 0 {
        named.push_str(&format!(", and {more} more"));
    }
    Some(format!(
        "{WEAKENED_TESTS}: this change edits no production Rust code, and it removes or weakens \
         assertions in {named}. ripr judges changed production code only, so it did not judge \
         what these tests no longer check. Confirm that another test still checks it, or put \
         the assertions back"
    ))
}

#[cfg(test)]
mod tests;
