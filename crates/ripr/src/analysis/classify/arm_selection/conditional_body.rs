//! #17871: a selected arm does not observe a body edit the arm may skip.
//!
//! `Kind::A => if strict { 10 } else { 21 }` (from `else { 20 }`) changes a
//! branch that a call with `strict == true` never evaluates. The input
//! `Kind::A` shows the arm ran, not that the changed branch did, so an exact
//! assertion on that call passes on both versions. The arm's selection
//! therefore confirms a one-line body edit only when the changed part of the
//! body is evaluated on every run of the arm.

use super::{arm_pattern_text, find_fat_arrow, same_pattern, without_comments};

/// Whether the part of the one-line arm body on `current` that differs from
/// its old line `before` is evaluated only on some runs of the arm: it sits
/// in a branch, a closure, a short-circuit operand or a skipping combinator
/// (`owner_pin::changed_part_evaluates_conditionally`). An old line that is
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
    super::super::owner_pin::changed_part_evaluates_conditionally(
        &current_body,
        old_body.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::arm_body_change_is_conditional;

    #[test]
    fn a_change_inside_a_branch_of_the_arm_body_is_conditional() {
        for (current, before) in [
            // The issue's case: the edit sits in the `else` branch.
            (
                "Kind::A => if strict { 10 } else { 21 },",
                "Kind::A => if strict { 10 } else { 20 },",
            ),
            // Either branch: which one a call takes is not read here.
            (
                "Kind::A => if strict { 11 } else { 20 },",
                "Kind::A => if strict { 10 } else { 20 },",
            ),
            // The branch condition itself.
            (
                "Some(0) => if cap > 4 { 10 } else { 20 },",
                "Some(0) => if cap > 3 { 10 } else { 20 },",
            ),
            // A short-circuit operand, a closure and a skipping combinator.
            (
                "Kind::A => strict && cap > 4,",
                "Kind::A => strict && cap > 3,",
            ),
            (
                "Kind::A => items.iter().map(|item| item + 2).sum(),",
                "Kind::A => items.iter().map(|item| item + 1).sum(),",
            ),
            (
                "Kind::A => fallback.unwrap_or(21),",
                "Kind::A => fallback.unwrap_or(20),",
            ),
            // A nested match in the body.
            (
                "Kind::A => match wide { true => Some(8), false => Some(5) },",
                "Kind::A => match wide { true => Some(9), false => Some(5) },",
            ),
        ] {
            assert!(arm_body_change_is_conditional(current, before), "{current}");
        }
    }

    #[test]
    fn a_change_the_arm_always_evaluates_is_not_conditional() {
        for (current, before) in [
            ("Kind::A => 11,", "Kind::A => 10,"),
            ("Kind::A => cap + 11,", "Kind::A => cap + 10,"),
            ("Some(0) => Some(5),", "Some(0) => Some(1),"),
            ("_ => Err(Error::Wide(2)),", "_ => Err(Error::Wide(1)),"),
            // The changed operand is outside the unchanged branch.
            (
                "Kind::A => (if strict { 10 } else { 20 }) + 2,",
                "Kind::A => (if strict { 10 } else { 20 }) + 1,",
            ),
            // Only a comment changed: the body is the same value.
            (
                "Kind::A => if strict { 10 } else { 20 }, // new",
                "Kind::A => if strict { 10 } else { 20 }, // old",
            ),
            // A body that opens a block on the arm line names no branch here.
            ("Kind::A => {", "Kind::B => {"),
        ] {
            assert!(
                !arm_body_change_is_conditional(current, before),
                "{current}"
            );
        }
    }

    #[test]
    fn an_unreadable_old_line_reads_the_whole_current_body() {
        // The old text is not this arm (a head cut, another pattern, two
        // arms): any conditional text in the current body refuses.
        for before in [
            "Kind::A =>",
            "Kind::B => if strict { 10 } else { 20 },",
            "Kind::A => 1, Kind::B => 2,",
        ] {
            assert!(
                arm_body_change_is_conditional("Kind::A => if strict { 10 } else { 21 },", before),
                "{before}"
            );
            assert!(
                !arm_body_change_is_conditional("Kind::A => 21,", before),
                "{before}"
            );
        }
    }
}
