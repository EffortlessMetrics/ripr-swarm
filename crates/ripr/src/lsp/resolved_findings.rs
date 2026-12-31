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
use crate::domain::{
    DiagnosticWitness, ExposureClass, Finding, OracleKind, OracleStrength, RelatedTest,
};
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
    /// The related test the two snapshots show is new for this finding
    /// (#21624); never a proximity-only test, and never a test that was
    /// already related while the gap was open.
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
/// a test that was already related while the gap was open. Naming that test
/// credits it with closing the gap. Only a new test is named: one with no
/// row (same file and name) in `before`. Row contents are not compared,
/// because producers derive some of them (`miss`, and for Python caller
/// rows the oracle text and kind) from the finding's class, so they move on
/// untouched tests when the class moves. A strengthened existing test is
/// therefore not named; the row still reports the line.
///
/// A new test counts when it has a row the fix-site picker could choose
/// (not proximity-only), carries an oracle, records no miss, and the row
/// alone could read `exposed` (strong or medium oracle strength, not weak,
/// smoke, or unknown). A name is given only when:
/// - neither snapshot's row list is bounded below its matched total (a
///   hidden row could make an old test look new); and
/// - there is exactly one such new test; or
/// - there are several and the witness-selected test is one of them.
///
/// Rows are static evidence, so a renamed test reads as new here. A doctest
/// is matched without the line its name carries (see [`line_free_name`]).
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
        left.file == right.file && line_free_name(&left.name) == line_free_name(&right.name)
    };
    let is_new = |test: &RelatedTest| !before.related_tests.iter().any(|row| same_test(row, test));
    let mut added: Vec<&RelatedTest> = Vec::new();
    for test in after.oracle_related_tests().filter(|test| {
        DiagnosticWitness::may_be_fix_site(test)
            && test.miss.is_none()
            && is_new(test)
            && new_test_row_alone_would_read_exposed(test)
    }) {
        if !added.iter().any(|known| same_test(known, test)) {
            added.push(test);
        }
    }
    if let [only] = added.as_slice() {
        return Some(only.name.clone());
    }
    let selected = DiagnosticWitness::selected_related_test(after)?;
    added
        .iter()
        .any(|test| same_test(test, selected))
        .then(|| selected.name.clone())
}

/// Whether this related-test row alone could credit `exposed` (#22081): the
/// new-test note must not name a weak oracle that cannot notice the change.
fn new_test_row_alone_would_read_exposed(test: &RelatedTest) -> bool {
    if test.oracle.is_none() {
        return false;
    }
    if matches!(
        test.oracle_kind,
        OracleKind::SmokeOnly | OracleKind::Unknown
    ) {
        return false;
    }
    matches!(
        test.oracle_strength,
        OracleStrength::Strong | OracleStrength::Medium
    )
}

/// A test name without the trailing ` (line N)` a doctest name carries
/// (`src/lib.rs - price (line 12)`). That line moves when text is added
/// above the example, which must not make the doctest read as a new test.
/// Two examples on one item then share a name, so a second example added to
/// an item that already had one is not named.
fn line_free_name(name: &str) -> &str {
    name.strip_suffix(')')
        .and_then(|rest| rest.rsplit_once(" (line "))
        .filter(|(_, line)| !line.is_empty() && line.bytes().all(|byte| byte.is_ascii_digit()))
        .map_or(name, |(head, _)| head)
}

fn was_open_gap(finding: &Finding) -> bool {
    finding.is_candidate_actionable() && is_actionable_gap_class(&finding.class)
}

fn is_now_exposed(finding: &Finding) -> bool {
    finding.is_candidate_actionable() && matches!(finding.class, ExposureClass::Exposed)
}

/// The human line for one row, in static vocabulary. A named test is stated
/// as what the snapshots show, a new related test, not as the test that
/// closed the gap: when one save both strengthens an existing test and adds
/// another, the rows cannot tell which did it (#21624).
pub(super) fn resolved_row_text(row: &ResolvedFinding) -> String {
    let by = row
        .test
        .as_deref()
        .map(|test| format!(" (new related test: `{test}`)"))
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

#[cfg(test)]
#[path = "resolved_findings_tests.rs"]
mod resolved_findings_tests;
