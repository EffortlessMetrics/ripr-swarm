//! Golden migration for #20297: the block of boundary cases.
//!
//! `check` gained a block that names the boundary cases of the changed
//! comparisons. Its rows are per fixture, so an old golden states nothing they
//! could be rebuilt from. [`without`] drops the one block from the actual
//! output, and the rest must then match the golden. A golden that carries the
//! block pins it. Until a sweep re-blesses the others, they accept any rows
//! under the exact heading. Check equivalence only, on `human.txt` only.
//!
//! Sweep: re-bless the goldens that lack the block and delete this module.

const HEADING: &str = "\nBoundary cases to test, if no test has them yet:\n";

/// `actual` without its block and the blank line above it. `None` when it has
/// no block, an empty one or two of them, or when `expected` pins one.
pub(super) fn without(expected: &str, actual: &str) -> Option<String> {
    if expected.contains(HEADING) {
        return None;
    }
    let (before, rest) = actual.split_once(HEADING)?;
    if rest.contains(HEADING) || !before.ends_with('\n') {
        return None;
    }
    let rows_len = rest
        .split_inclusive('\n')
        .take_while(|line| line.starts_with("  ") && !line.trim().is_empty())
        .map(str::len)
        .sum::<usize>();
    let after = rest.get(rows_len..)?;
    (rows_len > 0).then(|| format!("{before}{after}"))
}

#[cfg(test)]
mod tests {
    use super::{HEADING, without};
    use crate::reports::fixtures::wording_migrations::matches_after_migration;

    const OLD: &str = "Start here:\n  Evidence: x\n\nNext: go\n";

    fn block() -> String {
        format!("{HEADING}  src/a.rs:1 `a == b`\n  note\n")
    }

    #[test]
    fn a_golden_written_before_the_block_matches_the_rest() {
        let new = OLD.replacen("\nNext", &format!("{}\nNext", block()), 1);
        assert_eq!(without(OLD, &new).as_deref(), Some(OLD));
        assert!(matches_after_migration("human.txt", OLD, &new));
        assert!(!matches_after_migration("human-full.txt", OLD, &new));
        assert!(!matches_after_migration("check.json", OLD, &new));
        let drifted = new.replace("Next: go", "Next: stop");
        assert!(!matches_after_migration("human.txt", OLD, &drifted));
    }

    #[test]
    fn a_pinned_an_empty_or_a_second_block_is_drift() {
        let new = OLD.replacen("\nNext", &format!("{}\nNext", block()), 1);
        assert!(!matches_after_migration("human.txt", &new, OLD));
        let other = new.replace("a == b", "a == c");
        assert!(!matches_after_migration("human.txt", &new, &other));
        let twice = OLD.replacen("\nNext", &format!("{0}{0}\nNext", block()), 1);
        assert_eq!(without(OLD, &twice), None);
        let empty = OLD.replacen("\nNext", &format!("{HEADING}\nNext"), 1);
        assert_eq!(without(OLD, &empty), None);
    }
}
