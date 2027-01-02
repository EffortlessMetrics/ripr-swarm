//! RIPR-SPEC-0122 / #20248: what one `Hidden:` row says after its kind.
//!
//! The row prints the producer's reason whole, unless it quotes so much source
//! that the middle is left out. A test-gap row may add the test
//! file, when the selected finding does not already name it. The row writes no
//! reason of its own.

use super::super::sections::{
    digest_names_analyzer_limit, reach_claim_is_unsupported, suggested_test_file,
    trim_field_period, untraced_reach_no_path_finding,
};
use super::hidden_finding_reason;
use crate::domain::{ExposureClass, Finding};
use crate::output::path::display_path;
use crate::output::related_test_miss::headline_related_test_for_finding;
use crate::terminal_text::prose_path_text;

/// The two parts of a row after `kind:`: the reason, and the note about the
/// test (empty, or starting with `; `).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct HiddenTail {
    pub(super) reason: String,
    pub(super) note: String,
}

impl std::fmt::Display for HiddenTail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A note follows the reason mid-line, so the reason's period goes.
        let reason = if self.note.is_empty() {
            &self.reason
        } else {
            trim_field_period(&self.reason)
        };
        write!(f, "reason: {reason}{}", self.note)
    }
}

/// A reason longer than this quotes a very long source expression: no
/// producer's own wording comes near it.
const REASON_LIMIT: usize = 900;
/// How much of an oversized reason prints from each end.
const REASON_END: usize = 400;

/// A reason that fits prints as it is. An oversized one keeps its start and
/// its end, where the producers put the claim and the hedge, and says how much
/// of the middle it leaves out.
pub(super) fn without_oversized_middle(reason: String) -> String {
    let length = reason.chars().count();
    if length <= REASON_LIMIT {
        return reason;
    }
    let start: String = reason.chars().take(REASON_END).collect();
    let end: String = reason.chars().skip(length - REASON_END).collect();
    let left_out = length - 2 * REASON_END;
    format!("{start} … ({left_out} characters left out) … {end}")
}

/// `selected` is the finding shown in full above the `Hidden:` list.
pub(super) fn hidden_tail(finding: &Finding, selected: Option<&Finding>) -> HiddenTail {
    let reason = hidden_finding_reason(finding);
    let note = test_note(finding, selected);
    HiddenTail { reason, note }
}

/// The related test's file, as the digest prints it.
fn related_file(finding: &Finding) -> Option<String> {
    headline_related_test_for_finding(finding)
        .map(|test| prose_path_text(&display_path(&test.file)))
}

/// The test file a row notes: the producer's suggested file, else the related
/// test's.
fn test_file(finding: &Finding) -> Option<String> {
    suggested_test_file(finding)
        .map(prose_path_text)
        .or_else(|| related_file(finding))
}

/// The digest prints both the related test and the suggested file.
fn digest_names_file(finding: &Finding, file: &str) -> bool {
    [test_file(finding), related_file(finding)]
        .iter()
        .flatten()
        .any(|named| named == file)
}

fn test_note(finding: &Finding, selected: Option<&Finding>) -> String {
    if !is_gap_row(finding) {
        return String::new();
    }
    match test_file(finding) {
        Some(file) if selected.is_some_and(|shown| digest_names_file(shown, &file)) => {
            String::new()
        }
        Some(file) if finding.class == ExposureClass::NoStaticPath => {
            format!("; test file: {file} (no call path found)")
        }
        Some(file) if reach_claim_is_unsupported(&finding.class, &finding.ripr) => {
            format!("; test file: {file} (test reach not confirmed)")
        }
        Some(file) => format!("; test file: {file}"),
        None => String::new(),
    }
}

/// A current candidate-side finding whose class and evidence say a test falls
/// short. Unknown classes, analyzer limits and base-side evidence never
/// qualify, so no row turns an unknown into a gap.
fn is_gap_row(finding: &Finding) -> bool {
    matches!(
        finding.class,
        ExposureClass::WeaklyExposed
            | ExposureClass::ReachableUnrevealed
            | ExposureClass::NoStaticPath
    ) && finding.is_candidate_actionable()
        && finding.static_limit_kind.is_none()
        && !untraced_reach_no_path_finding(finding)
        && !digest_names_analyzer_limit(finding)
}

#[cfg(test)]
mod tests;
