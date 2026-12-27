//! Python headline related-test row selection (#14027).
//!
//! A same-diff stamp is a final tie-break between equally ranked Python rows.

use super::{Finding, LanguageId, RelatedTest};
use std::cmp::Reverse;

/// Evidence line prefix: `related_test_changed_in_diff: <file>:<line>`.
pub const RELATED_TEST_CHANGED_IN_DIFF_PREFIX: &str = "related_test_changed_in_diff: ";

/// Prefer a row the producer tied to the changed behavior. Otherwise compare
/// contributing rows by their recorded miss, path and strength. A Python diff
/// stamp only breaks ties at the resulting rank (#14027).
pub fn python_headline_related_test(finding: &Finding) -> Option<&RelatedTest> {
    let observers = finding.headline_observers();
    let has_observer_evidence = finding.has_headline_observer_evidence();
    // A finding can carry several evidence lines per test. Select the
    // uncertainty lines once, preserving their order for every row.
    let uncertain: Vec<_> = finding.uncertain_relations().collect();
    let eligible = |row: &RelatedTest| {
        finding.headline_candidate_in(row, uncertain.iter().copied())
            && (!has_observer_evidence
                || observers
                    .iter()
                    .any(|observer| std::ptr::eq(*observer, row)))
    };
    let first = finding
        .oracle_related_tests()
        .filter(|row| eligible(row))
        .min_by_key(|row| Reverse(finding.headline_row_rank(row)))?;
    if !matches!(finding.language, Some(LanguageId::Python)) {
        // #17731: equal rows keep producer order unless one of them supplies
        // the changed boundary input.
        return Some(finding.boundary_input_headline_row(first, eligible));
    }
    let rank = finding.headline_row_rank(first);
    let changed: Vec<(String, usize)> = finding
        .evidence
        .iter()
        .filter_map(|line| line.strip_prefix(RELATED_TEST_CHANGED_IN_DIFF_PREFIX))
        .filter_map(|reference| {
            let (file, line) = reference.trim().rsplit_once(':')?;
            Some((file.replace('\\', "/"), line.parse::<usize>().ok()?))
        })
        .collect();
    if changed.is_empty() {
        return Some(first);
    }
    finding
        .related_tests
        .iter()
        .find(|test| {
            let file = test.file.to_string_lossy().replace('\\', "/");
            eligible(test)
                && finding.headline_row_rank(test) == rank
                && changed
                    .iter()
                    .any(|(changed_file, line)| *line == test.line && *changed_file == file)
        })
        .or(Some(first))
}

#[cfg(test)]
mod tests;
