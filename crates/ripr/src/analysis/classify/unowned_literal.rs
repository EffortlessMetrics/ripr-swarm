//! RIPR-SPEC-0240 / #13843: string-literal text outside every function, with
//! no test seen reading it, is not a gap.
//!
//! A help-table row such as `summary: "Print a shell completion script.",`
//! sits in a `static` and has no owning function. Nothing calls it, so ripr
//! has no name to look for in a test; the only tests it relates are the ones
//! that share the file or a name token. Reach then reads `weak`, a
//! neighbour's oracle is graded as if it observed the row, and the finding
//! read `weakly_exposed` with a next step that points at assertions unrelated
//! to the text. The text is usually pinned somewhere ripr does not follow:
//! a golden file rendered through the binary, a snapshot of `--help`.
//!
//! The rule needs every link, read from the finding and the index:
//!
//! - the probe has no owner and no indexed function spans its line;
//! - the diff pairs the changed line with one removed line by position
//!   ([`ChangedFile::replaced_line_counterpart`]), and the two differ only
//!   inside string literals, as [`string_literal_spans`] reads them. A changed
//!   identifier, number or operator keeps today's reading, and so does an
//!   added line: a row inserted beside an edited one has no counterpart, and
//!   the probe's display `before` text (the nearest removed line) is not one.
//!   A probe on the removed half of the pair (a one-line struct row yields
//!   one for each side) is read through the same pair;
//! - reach is `weak` and every related test is a proximity relation
//!   ([`RelationReason::establishes_reach`] is false for each);
//! - no test assertion quotes a string literal the head side added. A
//!   base-side probe relates through the old text, so this keeps it from
//!   contradicting a head-side finding that a test asserts.
//!
//! A test whose assertion quotes the changed literal whole relates through
//! `assertion_target_affinity`, which establishes reach for a probe with no
//! function owner, so that finding keeps its own reading. Like every
//! RIPR-SPEC-0240 rule this only withholds: nothing is credited and the
//! actionability flip stays fail-closed. The withheld finding links no test:
//! the proximity relations it had are dropped and counted in its evidence.

use super::gap_admission::withhold_gap;
use crate::analysis::diff::ChangedFile;
use crate::analysis::extract::string_literal_spans;
use crate::analysis::rust_index::RustIndex;
use crate::domain::*;

const LIMIT: StaticLimitKind = StaticLimitKind::RustUnownedLiteralReaderUnresolved;
const FIRST_UNRESOLVED_EDGE: &str =
    "which code reads the changed string literal, and whether a test compares that text";

/// Withhold a gap on string-literal text that no function owns and no test is
/// seen reading. `changed` is the diff of the probe's file; without it nothing
/// is withheld. Returns `true` when the finding was rewritten to
/// `static_unknown`.
pub(in crate::analysis) fn withhold_unowned_literal_gap(
    finding: &mut Finding,
    index: &RustIndex,
    changed: Option<&ChangedFile>,
) -> bool {
    if finding.static_limit_kind.is_some()
        || !matches!(
            finding.class,
            ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
        )
        || finding.ripr.reach.state != StageState::Weak
        || finding.probe.owner.is_some()
    {
        return false;
    }
    let Some((before, after, line)) =
        changed.and_then(|changed| replacement_pair(finding, changed))
    else {
        return false;
    };
    if !differs_only_inside_string_literals(before, after) {
        return false;
    }
    // A base-side probe relates through its old text, so a test updated to
    // quote the new text relates only to the head-side probe. Withholding the
    // base side then says no test reads a row the head side says a test
    // asserts; keep both readings instead.
    if new_literal_quoted_by_a_test(index, before, after) {
        return false;
    }
    let file = &finding.probe.location.file;
    // The probe path may be absolute and the function's root-relative.
    let inside_a_function = index.functions().iter().any(|function| {
        file.ends_with(&function.file) && function.start_line <= line && line <= function.end_line
    });
    if inside_a_function {
        return false;
    }
    let proximity_only = !finding.related_tests.is_empty()
        && finding.related_tests.iter().all(|test| {
            test.relation_reason
                .is_some_and(|reason| !reason.establishes_reach(false))
        });
    if !proximity_only {
        return false;
    }
    let next_step = "The change is string-literal text outside every function, and no test is seen reading it: the only nearby tests share its file or a name token, so ripr links none of them and does not report a gap. Check whether a test compares this text, for example a golden file or rendered help output; add one only if none does.".to_string();
    withhold_gap(finding, LIMIT, FIRST_UNRESOLVED_EDGE, next_step, &[]);
    // #13843: a test that only shares the file or a name token never reaches
    // the literal. Listing it would point an agent at an unrelated oracle, so
    // the withheld finding names how many were dropped and links none.
    let dropped = std::mem::take(&mut finding.related_tests);
    finding.evidence.push(format!(
        "proximity_tests_unlinked: {} test(s) related only by file or name token",
        dropped.len()
    ));
    true
}

/// The old and new text of the diff's positional replacement pair that this
/// probe sits on, with the new-side line of the added half.
///
/// A head-side probe carries the added line as `after`; its old line is the
/// diff's counterpart, never the display `before` (the nearest removed line).
/// A base-side probe has no `after` and sits at the coordinate its replacement
/// run starts at, so its added half is found by matching the probe expression
/// to exactly one paired removed line recorded there. Anything else, including
/// two paired removed lines with the same text, is no pair.
fn replacement_pair<'a>(
    finding: &'a Finding,
    changed: &'a ChangedFile,
) -> Option<(&'a str, &'a str, usize)> {
    let line = finding.probe.location.line;
    if let Some(after) = finding.probe.after.as_deref() {
        let before = changed.replaced_line_counterpart(line)?;
        return Some((&before.text, after, line));
    }
    let expression = finding.probe.expression.trim();
    let mut paired = changed
        .replacement_counterparts()
        .into_iter()
        .filter(|(_, removed)| removed.new_side_line == line && removed.text.trim() == expression);
    let (added_line, removed) = paired.next()?;
    if paired.next().is_some() {
        return None;
    }
    let added = changed
        .added_lines
        .iter()
        .find(|added| added.new_side_line == added_line)?;
    Some((&removed.text, &added.text, added_line))
}

/// Whether an assertion of any indexed test contains, quotes included, a
/// string literal of `after` that `before` does not hold.
fn new_literal_quoted_by_a_test(index: &RustIndex, before: &str, after: &str) -> bool {
    let old_literals = literals(before);
    let new_literals: Vec<&str> = literals(after)
        .into_iter()
        .filter(|literal| !old_literals.contains(literal))
        .collect();
    !new_literals.is_empty()
        && index.tests().iter().any(|test| {
            test.assertions.iter().any(|assertion| {
                new_literals
                    .iter()
                    .any(|literal| assertion.text.contains(literal))
            })
        })
}

/// Each terminated string literal of `text`, delimiters included.
fn literals(text: &str) -> Vec<&str> {
    string_literal_spans(text)
        .into_iter()
        .filter_map(|(open, close, _)| text.get(open..=close))
        .collect()
}

/// Whether `before` and `after` differ, each holds a terminated string
/// literal, and the text outside their string literals is the same. Leading
/// and trailing whitespace is not compared: the diff side keeps the line's
/// indentation and the probe side may not.
fn differs_only_inside_string_literals(before: &str, after: &str) -> bool {
    let (Some(code_before), Some(code_after)) = (
        outside_string_literals(before),
        outside_string_literals(after),
    ) else {
        return false;
    };
    before.trim() != after.trim() && code_before.trim() == code_after.trim()
}

/// `text` with the contents of every terminated string literal removed, or
/// `None` when it holds no literal or a quote the shared scan left unpaired
/// (a line that begins or ends inside a multi-line string).
fn outside_string_literals(text: &str) -> Option<String> {
    let spans = string_literal_spans(text);
    if spans.is_empty() {
        return None;
    }
    let mut kept = String::new();
    let mut at = 0;
    for (open, close, _) in spans {
        kept.push_str(text.get(at..=open)?);
        at = close;
    }
    kept.push_str(text.get(at..)?);
    let quotes_kept = kept.matches('"').count();
    quotes_kept.is_multiple_of(2).then_some(kept)
}

#[cfg(test)]
mod tests;
