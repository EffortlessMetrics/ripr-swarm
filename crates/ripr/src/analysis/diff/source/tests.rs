#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]
//! The one-pass reconstruction answers what the line-by-line edits it
//! replaced answered (#17226).

use super::*;
use crate::analysis::diff::ChangedLine;

type OriginLines = Option<Vec<(Option<usize>, String)>>;

/// The reconstruction as it was: every changed line shifts the rest.
fn edited_line_by_line(new_source: &str, changed: &ChangedFile) -> OriginLines {
    let mut lines = new_source
        .lines()
        .enumerate()
        .map(|(index, text)| (Some(index + 1), text.to_string()))
        .collect::<Vec<_>>();
    let mut added = changed.added_lines.iter().collect::<Vec<_>>();
    added.sort_by_key(|line| std::cmp::Reverse(line.line));
    for line in added {
        let index = line.line.checked_sub(1)?;
        if lines.get(index)?.1 != line.text {
            return None;
        }
        lines.remove(index);
    }
    let mut removed = changed.removed_lines.iter().collect::<Vec<_>>();
    removed.sort_by_key(|line| line.line);
    for line in removed {
        let index = line.line.checked_sub(1)?;
        if index > lines.len() {
            return None;
        }
        lines.insert(index, (None, line.text.clone()));
    }
    Some(lines)
}

fn line(number: usize, text: &str) -> ChangedLine {
    ChangedLine {
        line: number,
        text: text.to_string(),
        new_side_line: number,
    }
}

/// Every set of added lines (right and wrong text, in and past the file) and
/// removed lines (repeats and gaps included) over a short source.
#[test]
fn one_pass_matches_the_line_by_line_edits() {
    let new_source = "a\nb\n\nd\n";
    let texts = ["a", "b", "", "d"];
    let (mut read, mut refused) = (0, 0);
    for added_set in 0u32..64 {
        let mut added = (0..6)
            .filter(|bit| added_set & (1 << bit) != 0)
            .map(|bit| match bit {
                4 => line(5, "past the end"),
                5 => line(2, "not b"),
                bit => line(bit + 1, texts[bit]),
            })
            .collect::<Vec<_>>();
        // The two entries for line 2 repeat a number, which a diff never does.
        if added_set & 0b10_0010 == 0b10_0010 {
            continue;
        }
        added.reverse();
        for removed_set in 0u32..256 {
            let removed = [0, 1, 2, 2, 3, 4, 5, 7]
                .into_iter()
                .enumerate()
                .filter(|(bit, _)| removed_set & (1 << bit) != 0)
                .map(|(bit, number)| line(number, &format!("old {bit}")))
                .collect::<Vec<_>>();
            let changed = ChangedFile {
                added_lines: added.clone(),
                removed_lines: removed,
                ..ChangedFile::default()
            };
            let expected = edited_line_by_line(new_source, &changed);
            match &expected {
                Some(_) => read += 1,
                None => refused += 1,
            }
            assert_eq!(
                reconstruct_old_lines_with_origins(new_source, &changed),
                expected,
                "{changed:?}"
            );
        }
    }
    assert!(
        read > 500 && refused > 500,
        "{read} read, {refused} refused"
    );
}

/// A blank line at the end of the old file keeps its line number, so a diff
/// that deletes it still finds it (#22410).
#[test]
fn a_deleted_blank_line_at_the_end_is_a_line_of_the_old_source() {
    for (new_source, removed, old_source) in [
        ("a\n", vec![line(2, "")], "a\n\n"),
        ("a\n", vec![line(2, ""), line(3, "")], "a\n\n\n"),
        ("a\n", vec![line(2, "  ")], "a\n  "),
        ("", vec![line(1, "a"), line(2, "")], "a\n\n"),
        ("", vec![line(1, "")], "\n"),
        ("a\n", vec![line(2, "b")], "a\nb"),
        ("a\n\n", vec![line(1, "b")], "b\na\n\n"),
    ] {
        let count = new_source.lines().count() + removed.len();
        let changed = ChangedFile {
            removed_lines: removed,
            ..ChangedFile::default()
        };
        let old = reconstruct_old_source(new_source, &changed);
        assert_eq!(old.as_deref(), Some(old_source));
        assert_eq!(old.map(|old| old.lines().count()), Some(count));
    }
}
