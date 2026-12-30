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
//! neither is one whose quotes were taken away. A comment and a line of another
//! string (`return """.."""`) did not run before either, so they hide nothing.

use super::no_behavior::multi_line_string_line_ranges;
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
    (old, old_source): (&[RangeInclusive<usize>], &str),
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
        let text = text.trim();
        if !text.is_empty() && !text.starts_with('#') && !matches!(text, "\"\"\"" | "'''") {
            to_old.insert(line, at);
            to_new.insert(at, line);
        }
    }
    // The lines after the first and before the last hold nothing but the text.
    let inside = |source: &str| -> Strings {
        let strings = multi_line_string_line_ranges(source).unwrap_or_default();
        strings
            .into_iter()
            .map(|lines| lines.start() + 1..=lines.end() - 1)
            .collect()
    };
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
    let old_text = [old, &inside(old_source)].concat();
    let new_text = [new, &inside(new_source)].concat();
    (
        quiet(new, &to_old, &old_text),
        quiet(old, &to_new, &new_text),
    )
}

#[cfg(test)]
mod tests;
