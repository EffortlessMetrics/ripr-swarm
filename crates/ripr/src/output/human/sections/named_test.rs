//! The related test the action line already names (#21212).
//!
//! When the action line says ripr cannot tell whether the test at one
//! location covers the change, the `Related test` line shows that test, so
//! the reader has one file to open, not two.

use crate::domain::{ExposureClass, Finding, RelatedTest};

const LOCATION_PREFIX: &str =
    "typescript_limitation_sample: typescript_dynamic_assertion_unresolved at ";

/// The related-test row holding the assertion the action line names, or
/// `None` when it names none (an `exposed` finding never does) or no row starts
/// at or above that line.
pub(super) fn named_by_the_action(finding: &Finding) -> Option<&RelatedTest> {
    if finding.class == ExposureClass::Exposed {
        return None;
    }
    let location = finding
        .evidence
        .iter()
        .find_map(|entry| entry.strip_prefix(LOCATION_PREFIX))?;
    let (file, line) = location.trim().rsplit_once(':')?;
    let line = line.parse::<usize>().ok()?;
    finding
        .related_tests
        .iter()
        .filter(|test| test.line <= line && crate::output::path::display_path(&test.file) == file)
        .max_by_key(|test| test.line)
}

#[cfg(test)]
mod tests;
