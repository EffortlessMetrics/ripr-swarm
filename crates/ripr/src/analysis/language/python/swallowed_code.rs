//! String statements that took the place of code.
//!
//! An edit of the text inside a string statement changes nothing the program
//! does. Quotes put around code do:
//!
//! ```python
//! def f(x):
//!     y = 0
//!     """          # added
//!     x = x + 1
//!     """          # added
//!     return x + y
//! ```
//!
//! The diff shows only the two lines of quotes; `x = x + 1` stands between
//! them unchanged and no longer runs. Such a string is no quiet place, and
//! neither is one whose quotes were taken away.

use super::workspace::line_is_in_ranges;
use crate::analysis::diff::ChangedFile;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

/// The string statements of one version, by their lines.
type Strings = Vec<RangeInclusive<usize>>;

/// The strings of the new and of the old source without those that hold an
/// unchanged line which is code in the other version.
pub(super) fn strings_over_strings(
    (new, new_source): (&[RangeInclusive<usize>], &str),
    old: &[RangeInclusive<usize>],
    changed: &ChangedFile,
) -> (Strings, Strings) {
    let quotes = ["\"\"\"", "'''", "\\"];
    if !changed
        .added_lines
        .iter()
        .chain(&changed.removed_lines)
        .any(|line| quotes.iter().any(|quote| line.text.contains(quote)))
    {
        return (new.to_vec(), old.to_vec());
    }
    let added: BTreeSet<usize> = changed.added_lines.iter().map(|line| line.line).collect();
    let removed: BTreeSet<usize> = changed.removed_lines.iter().map(|line| line.line).collect();
    // Both versions hold the unchanged lines in one order.
    let mut to_old = BTreeMap::new();
    let mut to_new = BTreeMap::new();
    let mut at = 0;
    for (index, text) in new_source.lines().enumerate() {
        let line = index + 1;
        if added.contains(&line) {
            continue;
        }
        at += 1;
        while removed.contains(&at) {
            at += 1;
        }
        // A blank line is no code, and the diff may pair any two of them.
        if !text.trim().is_empty() {
            to_old.insert(line, at);
            to_new.insert(at, line);
        }
    }
    let quiet = |strings: &[RangeInclusive<usize>],
                 lines: &BTreeMap<usize, usize>,
                 others: &[RangeInclusive<usize>]| {
        strings
            .iter()
            .filter(|string| {
                (**string)
                    .clone()
                    .filter_map(|line| lines.get(&line))
                    .all(|other| line_is_in_ranges(*other, others))
            })
            .cloned()
            .collect()
    };
    (quiet(new, &to_old, old), quiet(old, &to_new, new))
}

#[cfg(test)]
mod tests;
