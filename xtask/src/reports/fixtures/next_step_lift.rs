//! Golden migration for #20589: a selected gap's `Next step` is the action
//! line.
//!
//! Before #20589 the human `Start here` block opened with a pointer line and
//! printed the instruction further down:
//!
//! ```text
//!   State: a test gap to inspect or repair
//!   Safe next action: follow the Next step below; this is static advisory evidence only
//!   File: ./src/lib.rs:2
//!   ...
//!   Next step: Add boundary tests ...
//!   Evidence: ...
//! ```
//!
//! Now the `Next step` line stands where the pointer stood and is not printed
//! again. No plain or line rule can say that, because the new line's text is
//! another line of the same golden. This rule rewrites an old golden the same
//! way: the exact pointer line is replaced by the first `Next step` line
//! (with its wrapped four-space continuation lines) found before the block's
//! closing blank line, and that line is removed from its old place. A pointer
//! with no such line is left as written, so it still reads as drift. Like
//! every migration this is check equivalence only, on `human.txt` only.

/// The exact pointer lines old goldens carry: a selected test gap's, and the
/// two an unclear finding had. Sweep: once the queue has
/// turned over, re-bless the goldens that still carry them and delete this
/// module (#20589).
pub(super) const POINTER_LINES: [&str; 3] = [
    "  Safe next action: follow the Next step below; this is static advisory evidence only",
    "  Safe next action: look at the reason below before adding a test",
    "  Safe next action: look at the reason below and the existing tests before adding a test",
];

fn is_next_step_line(line: &str) -> bool {
    line.starts_with("  Next step: ") || line.starts_with("  Next step — ")
}

/// `expected` with every pointer line replaced by the `Next step` it points
/// at, or `None` when no pointer line could be rewritten.
pub(super) fn lift_next_steps(expected: &str) -> Option<String> {
    let mut lines: Vec<&str> = expected.split('\n').collect();
    let mut applied = false;
    let mut index = 0;
    while index < lines.len() {
        if POINTER_LINES.contains(&lines[index])
            && let Some((start, end)) = next_step_span(&lines, index + 1)
        {
            let step: Vec<&str> = lines.drain(start..end).collect();
            lines.splice(index..=index, step);
            applied = true;
        }
        index += 1;
    }
    applied.then(|| lines.join("\n"))
}

/// The half-open line range of the first `Next step` line at or after `from`
/// and its continuation lines, searching no further than the first blank
/// line.
fn next_step_span(lines: &[&str], from: usize) -> Option<(usize, usize)> {
    let mut start = from;
    loop {
        let line = lines.get(start)?;
        if line.is_empty() {
            return None;
        }
        if is_next_step_line(line) {
            break;
        }
        start += 1;
    }
    let mut end = start + 1;
    while lines.get(end).is_some_and(|line| line.starts_with("    ")) {
        end += 1;
    }
    Some((start, end))
}

#[cfg(test)]
mod tests {
    use super::{POINTER_LINES, lift_next_steps};

    const POINTER_LINE: &str = POINTER_LINES[0];

    fn old_block(step: &str) -> String {
        format!(
            "Start here:\n  State: a test gap to inspect or repair\n{POINTER_LINE}\n  File: ./src/lib.rs:2\n  Missing check: amount == 100\n{step}\n  Evidence: reach yes\n    - reach yes: detail\n\nNext: drill into the top finding:\n"
        )
    }

    fn new_block(step: &str) -> String {
        format!(
            "Start here:\n  State: a test gap to inspect or repair\n{step}\n  File: ./src/lib.rs:2\n  Missing check: amount == 100\n  Evidence: reach yes\n    - reach yes: detail\n\nNext: drill into the top finding:\n"
        )
    }

    #[test]
    fn the_pointer_line_becomes_the_next_step_it_pointed_at() {
        let step = "  Next step: Trace the changed value";
        for pointer in POINTER_LINES {
            assert_eq!(
                lift_next_steps(&old_block(step).replace(POINTER_LINE, pointer)),
                Some(new_block(step)),
                "{pointer}"
            );
        }
        for step in [
            "  Next step: Add boundary tests with exact assertions",
            "  Next step — Static limit: inspect the helper",
            "  Next step: Add boundary tests\n    with exact\n    assertions",
        ] {
            assert_eq!(
                lift_next_steps(&old_block(step)),
                Some(new_block(step)),
                "{step}"
            );
        }
    }

    /// Negative controls: nothing is rewritten without the exact pointer
    /// line, or when no `Next step` line sits in the same block.
    #[test]
    fn anything_else_is_left_as_written() {
        let step = "  Next step: Add boundary tests";
        let reworded = old_block(step).replace("this is static", "this is  static");
        assert_eq!(lift_next_steps(&reworded), None);
        assert_eq!(lift_next_steps(&new_block(step)), None);
        let no_step = old_block("  Related test: tests/a.rs:4 t");
        assert_eq!(lift_next_steps(&no_step), None);
        let step_in_later_block =
            format!("Start here:\n{POINTER_LINE}\n  File: ./src/lib.rs:2\n\nHidden:\n{step}\n");
        assert_eq!(lift_next_steps(&step_in_later_block), None);
    }

    /// The rewrite moves one line and deletes one line; every other byte of
    /// the golden is kept, so unrelated drift still fails the comparison.
    #[test]
    fn other_drift_survives_the_rewrite() {
        let step = "  Next step: Add boundary tests";
        let drifted = old_block(step).replace("amount == 100", "amount == 99");
        let lifted = lift_next_steps(&drifted);
        assert!(lifted.is_some());
        assert_ne!(lifted, Some(new_block(step)));
    }

    /// The drift message names the line that failed, not the pointer line this
    /// module accepts.
    #[test]
    fn the_drift_hint_skips_the_accepted_pointer_line() {
        let step = "  Next step: Add boundary tests";
        let expected = old_block(step).replace("reach yes: detail", "reach yes: cut…");
        let hint = crate::reports::fixtures::first_line_difference(
            &super::super::wording_migrations::in_current_wording("human.txt", &expected),
            &new_block(step),
        )
        .unwrap_or_default();
        assert!(hint.contains("reach yes: cut…"), "{hint}");
        assert!(!hint.contains("Safe next action"), "{hint}");
        // Another surface has no such migration, so its text is compared raw.
        assert_eq!(
            super::super::wording_migrations::in_current_wording("check.json", &expected),
            expected
        );
    }
}
