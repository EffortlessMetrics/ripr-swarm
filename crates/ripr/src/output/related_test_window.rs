//! The related tests and per-test evidence one finding carries on a surface
//! with a byte budget: MCP gap documents and editor diagnostic data.
//!
//! A heavily tested owner has a hundred related tests and several evidence
//! lines for each. Unbounded, one such finding used up the budget and pushed
//! the others out (#18045, #21107). Display bounding only: no class, readiness
//! or credit reads the window.

use crate::domain::{Finding, RelatedTest};
use std::collections::BTreeSet;

/// Most related-test rows one finding carries; the same per-finding cap as the
/// check JSON (`MAX_RELATED_TESTS_PER_FINDING_JSON`). `related_tests_total`
/// keeps the full count, so the omission stays disclosed.
pub(crate) const MAX_RELATED_TESTS: usize = 8;

/// Most related tests whose per-test evidence lines an editor diagnostic
/// carries. The data holds the lines twice, for the finding and for its group,
/// and a document's findings share one byte budget.
pub(crate) const MAX_RELATED_TESTS_WITH_EVIDENCE: usize = 3;

/// The rows an editor diagnostic carries: the headline test first, so the row
/// the message is about is never the one left out, then producer order.
pub(crate) fn headline_first_related_tests(finding: &Finding) -> Vec<&RelatedTest> {
    let headline = finding.headline_related_test();
    let is_headline = |test: &RelatedTest| headline.is_some_and(|row| std::ptr::eq(row, test));
    headline
        .into_iter()
        .chain(
            finding
                .related_tests
                .iter()
                .filter(|test| !is_headline(test)),
        )
        .take(MAX_RELATED_TESTS)
        .collect()
}

/// The test a per-test evidence line names: `... (<name>)`, or
/// `... (<name>) at <file>:<line>` for a test only loosely tied to the owner.
fn evidence_line_test_name(line: &str) -> Option<&str> {
    let body = line
        .strip_suffix(')')
        .or_else(|| line.rsplit_once(") at ").map(|(body, _)| body))?;
    body.rsplit_once(" (").map(|(_, name)| name)
}

/// The producer's `evidence` lines without the per-test lines of related tests
/// that are not `retained`, and how many lines were dropped. A Python finding
/// writes several lines per candidate test ([`evidence_line_test_name`]);
/// on a heavily tested owner (113 tests in python-slugify) that alone is
/// ~53 KB. A line is dropped only when the test it names is an omitted row
/// that no retained row shares a name with; every other line, and the
/// order, is kept as produced.
pub(crate) fn bounded_evidence(
    evidence: &[String],
    related_tests: &[RelatedTest],
    retained: &[&RelatedTest],
) -> (Vec<String>, usize) {
    let kept = retained
        .iter()
        .map(|test| test.name.as_str())
        .collect::<BTreeSet<_>>();
    let dropped = related_tests
        .iter()
        .map(|test| test.name.as_str())
        .filter(|name| !kept.contains(name))
        .collect::<BTreeSet<_>>();
    if dropped.is_empty() {
        return (evidence.to_vec(), 0);
    }
    let per_omitted_test =
        |line: &str| evidence_line_test_name(line).is_some_and(|name| dropped.contains(name));
    let kept = evidence
        .iter()
        .filter(|line| !per_omitted_test(line))
        .cloned()
        .collect::<Vec<_>>();
    let omitted = evidence.len() - kept.len();
    (kept, omitted)
}
