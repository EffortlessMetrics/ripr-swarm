//! Findings that became `exposed` since the previous committed snapshot
//! (#13636).
//!
//! When a user adds a test that appears to observe a changed behavior and
//! saves, the gap's diagnostic simply stops being published: the actionable
//! profile never publishes an `exposed` finding. Without a note the editor
//! goes quiet, which reads the same as an analysis failure. This module is
//! the single owner of that transition: at commit time it compares the
//! previous and the new snapshot and names the findings whose gap class
//! moved to `exposed`. Status projects the rows and clients only render
//! them.
//!
//! Conservative by construction:
//! - a row needs the same finding identity in both snapshots of the same
//!   root, candidate-current both times. A finding that is merely absent
//!   (deleted code, a changed diff scope) is never reported as exposed;
//! - the wording is static evidence ("a test appears to observe the changed
//!   behavior"), never a runtime mutation outcome.

use super::diagnostics::is_actionable_gap_class;
use super::state::AnalysisSnapshot;
use crate::domain::{DiagnosticWitness, ExposureClass, Finding, RelatedTest};
use serde_json::Value;

/// Upper bound on listed rows; the count stays exact.
pub(super) const MAX_RESOLVED_FINDING_ROWS: usize = 20;

/// One finding whose gap became `exposed` since the previous snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ResolvedFinding {
    /// Workspace-relative source path, `/`-separated.
    pub(super) path: String,
    /// One-based source line of the changed behavior.
    pub(super) line: usize,
    /// The changed expression, as the finding names it.
    pub(super) expression: String,
    /// The gap class the previous snapshot carried, such as
    /// `weakly_exposed`.
    pub(super) previous_class: &'static str,
    /// The related test the two snapshots show is new or changed for this
    /// finding (#21624); never a proximity-only test, and never a test that
    /// read the same while the gap was open.
    pub(super) test: Option<String>,
}

/// The findings that were candidate-current actionable gaps in `previous`
/// and are candidate-current `exposed` in `current`, matched by finding id.
/// Empty when the roots differ. Sorted by path and line.
pub(super) fn resolved_since(
    previous: &AnalysisSnapshot,
    current: &AnalysisSnapshot,
) -> Vec<ResolvedFinding> {
    if previous.root != current.root {
        return Vec::new();
    }
    // Indexed once: this runs while the commit holds its locks.
    let current_by_id = current
        .findings
        .iter()
        .map(|finding| (finding.id.as_str(), finding))
        .collect::<std::collections::HashMap<_, _>>();
    let mut rows = previous
        .findings
        .iter()
        .filter(|finding| was_open_gap(finding))
        .filter_map(|before| {
            let after = *current_by_id.get(before.id.as_str())?;
            is_now_exposed(after).then(|| ResolvedFinding {
                path: after
                    .probe
                    .location
                    .file
                    .to_string_lossy()
                    .replace('\\', "/"),
                line: after.probe.location.line,
                expression: after.probe.expression.clone(),
                previous_class: before.class.as_str(),
                test: closing_test_name(before, after),
            })
        })
        .collect::<Vec<_>>();
    rows.sort_by(|left, right| {
        (&left.path, left.line, &left.expression).cmp(&(&right.path, right.line, &right.expression))
    });
    rows.dedup();
    rows
}

/// The test to name for a finding that moved to `exposed` (#21624).
///
/// The witness picker chooses a fix site, which for an exposed finding can be
/// a test whose rows read the same as while the gap was open. Naming that
/// test credits it with closing the gap. Rows are compared per test (file
/// and name), as sets that ignore the line, because one test can carry
/// several rows. A name is given only when:
/// - neither snapshot's row list is bounded below its matched total (a
///   hidden row could make an old test look new); and
/// - exactly one test with no rows in `before` has a row the fix-site
///   picker could choose (not proximity-only) that records no miss; or
/// - the witness-selected test's rows differ from `before` and no other
///   such new test competes with it.
///
/// Otherwise the row carries no test name. Rows are static evidence, so a
/// renamed test reads as new here.
fn closing_test_name(before: &Finding, after: &Finding) -> Option<String> {
    let bounded = |finding: &Finding| {
        finding
            .related_tests_matched_total
            .is_some_and(|total| total > finding.related_tests.len())
    };
    if bounded(before) || bounded(after) {
        return None;
    }
    let same_test = |left: &RelatedTest, right: &RelatedTest| {
        left.file == right.file && left.name == right.name
    };
    let same_row = |left: &RelatedTest, right: &RelatedTest| {
        left.oracle == right.oracle
            && left.oracle_kind == right.oracle_kind
            && left.oracle_strength == right.oracle_strength
            && left.miss == right.miss
            && left.role == right.role
    };
    let rows = |finding: &'_ Finding, test: &RelatedTest| -> Vec<RelatedTest> {
        finding
            .related_tests
            .iter()
            .filter(|row| same_test(row, test))
            .cloned()
            .collect()
    };
    // New when `before` has no row for the test; changed when the two row
    // sets differ in either direction.
    let is_new = |test: &RelatedTest| rows(before, test).is_empty();
    let changed = |test: &RelatedTest| {
        let (earlier, later) = (rows(before, test), rows(after, test));
        let covered = |from: &[RelatedTest], by: &[RelatedTest]| {
            from.iter()
                .all(|row| by.iter().any(|other| same_row(row, other)))
        };
        earlier.len() != later.len() || !covered(&earlier, &later) || !covered(&later, &earlier)
    };
    let mut added: Vec<&RelatedTest> = Vec::new();
    for test in after.oracle_related_tests().filter(|test| {
        DiagnosticWitness::may_be_fix_site(test) && test.miss.is_none() && is_new(test)
    }) {
        if !added.iter().any(|known| same_test(known, test)) {
            added.push(test);
        }
    }
    if let [only] = added.as_slice() {
        return Some(only.name.clone());
    }
    let selected = DiagnosticWitness::selected_related_test(after)?;
    let competes = !added.is_empty() && !added.iter().any(|test| same_test(test, selected));
    (changed(selected) && !competes).then(|| selected.name.clone())
}

fn was_open_gap(finding: &Finding) -> bool {
    finding.is_candidate_actionable() && is_actionable_gap_class(&finding.class)
}

fn is_now_exposed(finding: &Finding) -> bool {
    finding.is_candidate_actionable() && matches!(finding.class, ExposureClass::Exposed)
}

/// The human line for one row, in static vocabulary.
pub(super) fn resolved_row_text(row: &ResolvedFinding) -> String {
    let by = row
        .test
        .as_deref()
        .map(|test| format!(" (`{test}`)"))
        .unwrap_or_default();
    format!(
        "{}:{}: now exposed: a test appears to observe the changed behavior{by}",
        row.path, row.line
    )
}

/// The `resolved_findings` member of the analysis status payload: the exact
/// count, at most [`MAX_RESOLVED_FINDING_ROWS`] rows, and how many were left
/// out. `count` is 0 with no rows when nothing moved.
pub(super) fn resolved_findings_status(rows: &[ResolvedFinding]) -> Value {
    let listed = rows
        .iter()
        .take(MAX_RESOLVED_FINDING_ROWS)
        .map(|row| {
            serde_json::json!({
                "path": row.path,
                "line": row.line,
                "expression": row.expression,
                "previous_class": row.previous_class,
                "class": ExposureClass::Exposed.as_str(),
                "test": row.test,
                "text": resolved_row_text(row),
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!({
        "count": rows.len(),
        "rows": listed,
        "omitted": rows.len().saturating_sub(MAX_RESOLVED_FINDING_ROWS),
        "evidence": "static",
    })
}
