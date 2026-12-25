//! The header of an inserted `if` arm no observed input enters (#11739,
//! RIPR-SPEC-0260, "Inserted arms").
//!
//! `guard_activation.rs` asks whether an input reaches a changed line. The
//! header of an arm runs for every input, so it answered nothing for an edit
//! that inserts the whole arm: click's added `if not arg: continue` read
//! `exposed` on the header while its body read `weakly_exposed`. When no
//! input enters the arm, the owner does what it did before the edit, so the
//! header has the same gap as the body.

use super::PythonOwner;
use super::assertion_selection::PythonAssertionFocus;
use super::guard_activation::{GuardedArmGap, python_guarded_arm_gap};
use super::related_tests::PythonRelatedCandidate;
use crate::analysis::diff::ChangedLine;

/// The first body line of the arm `header` opens, when the edit inserted the
/// whole arm. `replaces` says whether an added line stands in for an old one.
///
/// `None` when any line of the arm existed before (an `if` wrapped around old
/// code stops that code for the inputs that fail it), when an `if` has an
/// `elif` or `else` arm, which runs for exactly those inputs, or when the
/// owner itself is new, so it had no earlier behavior to keep.
pub(super) fn inserted_arm_body(
    source: &str,
    owner: &PythonOwner,
    header: &ChangedLine,
    added: &[ChangedLine],
    removed: &[ChangedLine],
    replaces: impl Fn(usize) -> bool,
) -> Option<usize> {
    let text = super::arm_activation::strip_comment(&header.text).trim();
    let opens_chain = text.starts_with("if ");
    if !(opens_chain || text.starts_with("elif ")) || !text.ends_with(':') {
        return None;
    }
    let lines = super::line_index::line_index(source);
    let indent = lines.indent(header.line.checked_sub(1)?)?;
    let mut first = None;
    let inserted = |line: usize, text: &str| {
        !replaces(line)
            && added.iter().any(|other| other.line == line)
            && !removed.iter().any(|old| old.text.trim() == text.trim())
    };
    let owner_line = lines.line(owner.start_line.checked_sub(1)?)?;
    if !inserted(header.line, &header.text) || inserted(owner.start_line, owner_line) {
        return None;
    }
    for index in header.line..lines.len() {
        let text = lines.line(index)?;
        let (masked, _) = lines.triple(index)?;
        if !masked && (text.trim().is_empty() || text.trim_start().starts_with('#')) {
            continue;
        }
        if !masked && lines.indent(index)? <= indent {
            let next = text.trim_start();
            if opens_chain
                && lines.indent(index)? == indent
                && (next.starts_with("elif ") || next.starts_with("else:"))
            {
                return None;
            }
            break;
        }
        if !inserted(index + 1, text) {
            return None;
        }
        first.get_or_insert(index + 1);
    }
    first
}

/// The guarded-arm gap of the inserted arm's body, told about its header.
pub(super) fn python_inserted_guard_gap(
    owner: &PythonOwner,
    owner_source: &str,
    body: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<GuardedArmGap> {
    let mut gap = python_guarded_arm_gap(owner, owner_source, body, related_candidates, focus)?;
    gap.reason = gap.reason.replace(
        "the changed line never executes under an observed input",
        "the inserted arm never runs under an observed input, so no observed call can notice it",
    );
    gap.inserted_header = true;
    Some(gap)
}
