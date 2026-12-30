#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::strings_over_strings;
use crate::analysis::diff::{ChangedFile, ChangedLine};
use std::ops::RangeInclusive;

/// Splits a diff of one file (every line starts with ` `, `+` or `-`) into the
/// change, the new and the old source.
fn change(diff: &str) -> (ChangedFile, String, String) {
    let mut changed = ChangedFile::default();
    let mut source = String::new();
    let mut before = String::new();
    let (mut old, mut new) = (1, 1);
    for line in diff.lines() {
        let (mark, text) = line.split_at_checked(1).unwrap_or((" ", ""));
        let at = |line| ChangedLine {
            line,
            text: text.to_string(),
            new_side_line: new,
        };
        match mark {
            "+" => changed.added_lines.push(at(new)),
            "-" => changed.removed_lines.push(at(old)),
            _ => {}
        }
        if mark != "+" {
            old += 1;
            before.push_str(text);
            before.push('\n');
        }
        if mark != "-" {
            new += 1;
            source.push_str(text);
            source.push('\n');
        }
    }
    (changed, source, before)
}

fn kept(
    diff: &str,
    new: Option<RangeInclusive<usize>>,
    old: Option<RangeInclusive<usize>>,
) -> (usize, usize) {
    let (changed, source, before) = change(diff);
    let (new, old) = (Vec::from_iter(new), Vec::from_iter(old));
    let (new, old) = strings_over_strings((&new, &source), (&old, &before), &changed);
    (new.len(), old.len())
}

#[test]
fn quotes_around_code_are_no_quiet_string() {
    let wrapped = " y = 0\n+\"\"\"\n x = x + 1\n+\"\"\"\n z = 1\n";
    assert_eq!(kept(wrapped, Some(2..=4), None), (0, 0));
    let unwrapped = " y = 0\n-\"\"\"\n x = x + 1\n-\"\"\"\n z = 1\n";
    assert_eq!(kept(unwrapped, None, Some(2..=4)), (0, 0));
    // The closing quotes moved down over code.
    let moved = " \"\"\"\n note\n-\"\"\"\n x = x + 1\n+\"\"\"\n";
    assert_eq!(kept(moved, Some(1..=4), Some(1..=3)), (0, 1));
}

#[test]
fn an_edited_or_new_string_stays_quiet() {
    let edited = " y = 0\n \"\"\"\n-old\n+new\n \"\"\"\n";
    assert_eq!(kept(edited, Some(2..=4), Some(2..=4)), (1, 1));
    // The first line holds the quotes and changes with the text.
    let opened = "-\"\"\"Old.\n+\"\"\"New.\n more\n \"\"\"\n";
    assert_eq!(kept(opened, Some(1..=3), Some(1..=3)), (1, 1));
    // The diff pairs a blank line of the new string with one between functions.
    let added = " y = 0\n+\"\"\"Text.\n \n+More.\n+\"\"\"\n";
    assert_eq!(kept(added, Some(2..=5), None), (1, 0));
}

#[test]
fn text_that_did_not_run_before_is_no_swallowed_code() {
    // The string statement becomes the returned value: its opening line says so.
    let returned = "-\"\"\"\n+x = \"\"\"\n [\n-red\n+red,\n \"\"\"\n";
    assert_eq!(kept(returned, None, Some(1..=4)), (0, 1));
    let stated = "-x = \"\"\"\n+\"\"\"\n [\n-red\n+red,\n \"\"\"\n";
    assert_eq!(kept(stated, Some(1..=4), None), (1, 0));
    let comments = "+\"\"\"\n-# start\n # keep\n+\"\"\"\n";
    assert_eq!(kept(comments, Some(1..=3), None), (1, 0));
}
