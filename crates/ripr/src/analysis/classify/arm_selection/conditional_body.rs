//! #17871: a selected arm does not observe a body edit the arm may skip.
//!
//! `Kind::A => if strict { 10 } else { 21 }` (from `else { 20 }`) changes a
//! branch that a call with `strict == true` never evaluates. The input
//! `Kind::A` shows the arm ran, not that the changed branch did, so an exact
//! assertion on that call passes on both versions. The arm's selection
//! therefore confirms a one-line body edit only when the changed part of the
//! body is evaluated on every run of the arm.

use super::{arm_pattern_text, find_fat_arrow, same_pattern, without_comments};
use crate::analysis::classify::changed_span::{ChangedSpan, with_kept_value_replaced};

/// Whether the part of the one-line arm body on `current` that differs from
/// its old line `before` is evaluated only on some runs of the arm: it sits
/// in a branch, a closure, a short-circuit operand or a skipping combinator
/// (`owner_pin::changed_part_evaluates_conditionally`), or it sits inside a
/// value-collapsing step such as `min` (`owner_pin::changed_part_may_collapse`),
/// which can give one value for both versions. An old line that is
/// not this arm with a readable body leaves the whole current body to that
/// reading, so any conditional text in it refuses. An arm whose body did not
/// change (a comment edit) is not conditional.
pub(super) fn arm_body_change_is_conditional(current: &str, before: &str) -> bool {
    let body = |line: &str| {
        let arrow = find_fat_arrow(line)?;
        let body = without_comments(&line[arrow + 2..])?;
        Some(body.trim().trim_end_matches(',').trim_end().to_string())
    };
    let Some(current_body) = body(current) else {
        return false;
    };
    let old_body = arm_pattern_text(before)
        .zip(arm_pattern_text(current))
        .filter(|(old, new)| same_pattern(old, new))
        .and_then(|_| body(before));
    if old_body.as_deref() == Some(current_body.as_str()) {
        return false;
    }
    // A rewrite of the whole body (`1` to
    // `u64::try_from(ms.div_ceil(1000)).unwrap_or(u64::MAX).max(1)`) has no
    // changed part inside a branch: every run of the arm evaluates the new
    // body, so the arm keeps its reading.
    if old_body
        .as_deref()
        .is_some_and(|old| is_whole_body_rewrite(&current_body, old))
    {
        // #19182: `7` to `if strict { 7 } else { 21 }` keeps the old value
        // in one branch, so a run through that branch returns the same
        // value on both versions. Where the old body reappears whole at a
        // place the new body may skip, the arm's selection does not confirm
        // the rewrite.
        return old_body
            .as_deref()
            .is_some_and(|old| keeps_old_value_conditionally(&current_body, old));
    }
    // #17871 (arm sibling of #17872): `Kind::A => cap.min(10)` to
    // `cap.min(11)` at `cap == 3` returns 3 on both versions. A changed part
    // inside a value-collapsing step is not confirmed by the arm's
    // selection either. Nothing here evaluates the arm, so this refuses
    // every such edit, including one the pinned input does separate.
    if old_body
        .as_deref()
        .is_some_and(|old| super::super::owner_pin::changed_part_may_collapse(&current_body, old))
    {
        return true;
    }
    super::super::owner_pin::changed_part_evaluates_conditionally(
        &current_body,
        old_body.as_deref(),
    )
}

/// Whether the change from `old` to `current` replaces the whole one-line
/// body: the changed span covers the body's tail expression and removes all
/// of the old text. A body that does not read as one tail is not a rewrite
/// here and keeps the conditional reading.
fn is_whole_body_rewrite(current: &str, old: &str) -> bool {
    let squeeze =
        |text: &str| -> String { text.chars().filter(|ch| !ch.is_whitespace()).collect() };
    ChangedSpan::of(current, Some(old))
        .is_some_and(|span| span.covering == span.tail && squeeze(&span.removed) == squeeze(old))
}

/// Whether `old` reappears whole in `current` at a place that only some
/// runs evaluate: a branch value, a fallback argument, a short-circuit
/// operand or a closure body. Each such place is read as an edit at that
/// place, with the same conditional reading a localized edit gets.
fn keeps_old_value_conditionally(current: &str, old: &str) -> bool {
    with_kept_value_replaced(current, old)
        .iter()
        .any(|replaced| {
            super::super::owner_pin::changed_part_evaluates_conditionally(current, Some(replaced))
        })
}

#[cfg(test)]
mod tests;
