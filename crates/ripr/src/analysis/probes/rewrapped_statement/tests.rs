#![cfg(not(ripr_lib_test_skip = "analysis::probes"))]
use super::unchanged_statement_lines;
use crate::analysis::diff::{ChangedFile, ChangedLine};

/// The one replacement block git writes for `old` to `new`: every line
/// between their shared first and last lines.
fn one_block(old: &str, new: &str) -> ChangedFile {
    let (old, new) = (
        old.lines().collect::<Vec<_>>(),
        new.lines().collect::<Vec<_>>(),
    );
    let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut changed = ChangedFile::default();
    for (at, text) in new.iter().enumerate().take(new.len() - end).skip(start) {
        changed.added_lines.push(ChangedLine {
            line: at + 1,
            new_side_line: at + 1,
            text: (*text).to_string(),
        });
    }
    for (at, text) in old.iter().enumerate().take(old.len() - end).skip(start) {
        changed.removed_lines.push(ChangedLine {
            line: at + 1,
            new_side_line: start + 1,
            text: (*text).to_string(),
        });
    }
    changed
}

/// The added and removed lines of the block that still seed a probe.
fn kept(old: &str, new: &str) -> (Vec<usize>, Vec<usize>) {
    kept_beside(old, new, &|_| false)
}

fn kept_beside(old: &str, new: &str, opaque: &dyn Fn(usize) -> bool) -> (Vec<usize>, Vec<usize>) {
    let changed = one_block(old, new);
    assert!(!changed.added_lines.is_empty() && !changed.removed_lines.is_empty());
    let unchanged = unchanged_statement_lines(&changed, new, old, opaque, &|_| false);
    let left = |lines: &[ChangedLine], gone: &std::collections::BTreeSet<usize>| {
        lines
            .iter()
            .map(|line| line.line)
            .filter(|line| !gone.contains(line))
            .collect::<Vec<_>>()
    };
    (
        left(&changed.added_lines, &unchanged.added),
        left(&changed.removed_lines, &unchanged.removed),
    )
}

const ONE_LINE: &str = "fn f(a: &str) -> String {\n    let out: String = a.chars().filter(|x| ok(x)).collect();\n    out\n}\n";

#[test]
fn a_call_added_to_a_rewrapped_chain_keeps_only_its_line() {
    let new = "fn f(a: &str) -> String {\n    let out: String = a\n        .chars()\n        .filter(|x| ok(x))\n        .flat_map(lower)\n        .collect();\n    out\n}\n";
    assert_eq!(kept(ONE_LINE, new), (vec![5], vec![]));
    // An edited step keeps its line and the old line it changed.
    let new = "fn f(a: &str) -> String {\n    let out: String = a\n        .chars()\n        .filter(|x| bad(x))\n        .collect();\n    out\n}\n";
    assert_eq!(kept(ONE_LINE, new), (vec![4], vec![2]));
    // Two edits: the lines between them stay too.
    let new = "fn f(a: &str) -> String {\n    let out: String = a\n        .bytes()\n        .filter(|x| ok(x))\n        .rev()\n        .collect();\n    out\n}\n";
    assert_eq!(kept(ONE_LINE, new), (vec![3, 4, 5], vec![2]));
}

#[test]
fn a_removed_call_keeps_the_line_it_was_cut_from() {
    // Joined onto one line: the removed step's own line, and the line that
    // lost it.
    let old = "fn f(a: &str) -> String {\n    let out: String = a\n        .chars()\n        .rev()\n        .filter(|x| ok(x))\n        .collect();\n    out\n}\n";
    assert_eq!(kept(old, ONE_LINE), (vec![2], vec![4]));
    // Split over lines: the step that now follows the cut.
    let old = "fn f(a: &str) -> String {\n    let out: String = a.trim().chars().filter(|x| ok(x)).collect();\n    out\n}\n";
    let new = "fn f(a: &str) -> String {\n    let out: String = a\n        .chars()\n        .filter(|x| ok(x))\n        .collect();\n    out\n}\n";
    assert_eq!(kept(old, new), (vec![3], vec![2]));
}

#[test]
fn neighbouring_statements_are_compared_one_by_one() {
    let old = "fn f(a: &str, b: &str) {\n    let a = a.chars().rev().count();\n    let b = b.chars().rev().count();\n    use_both(a, b);\n}\n";
    let new = "fn f(a: &str, b: &str) {\n    let a = a\n        .chars()\n        .rev()\n        .skip(1)\n        .count();\n    let b = b\n        .chars()\n        .skip(2)\n        .rev()\n        .count();\n    use_both(a, b);\n}\n";
    assert_eq!(kept(old, new), (vec![5, 9], vec![]));
    // One more statement than before: read as one run, so everything from
    // the first difference to the last stays.
    let new = "fn f(a: &str, b: &str) {\n    let a = a\n        .chars()\n        .rev()\n        .count();\n    log(a);\n    let b = b.chars().rev().count();\n    use_both(a, b);\n}\n";
    let (added, removed) = kept(old, new);
    assert_eq!((added, removed), (vec![6], vec![]));
}

#[test]
fn a_trailing_comma_from_wrapping_is_no_edit_but_a_tuple_comma_is() {
    let old = "fn f(a: u8, b: u8) -> u8 {\n    g(a, b, 1)\n}\n";
    let new = "fn f(a: u8, b: u8) -> u8 {\n    g(\n        a,\n        b,\n        2,\n    )\n}\n";
    assert_eq!(kept(old, new), (vec![5], vec![2]));
    let old = "fn f(a: u8) -> (u8,) {\n    id((a))\n}\n";
    let new = "fn f(a: u8) -> (u8,) {\n    id(\n        (a,),\n    )\n}\n";
    let (added, _) = kept(old, new);
    assert!(added.contains(&3), "{added:?}");
}

#[test]
fn an_edit_on_a_line_of_closers_keeps_a_line_that_can_be_probed() {
    let old = "fn f(a: u8) -> u8 {\n    g(a, 1)\n}\n";
    let new = "fn f(a: u8) -> u8 {\n    g(\n        a,\n        1,\n    );\n}\n";
    let (added, _) = kept(old, new);
    assert!(added.contains(&2) && added.contains(&5), "{added:?}");
}

#[test]
fn what_the_parser_cannot_settle_stays_probed() {
    let new = "fn f(a: &str) -> String {\n    let out: String = a\n        .chars()\n        .filter(|x| ok(x))\n        .flat_map(lower)\n        .collect();\n    out\n}\n";
    // A macro that reads tokens or position sits on one of the lines.
    let all = (vec![2, 3, 4, 5, 6], vec![2]);
    assert_eq!(kept_beside(ONE_LINE, new, &|line| line == 3), all);
    // Either file fails to parse.
    let broken = format!("{new}fn (\n");
    let old_broken = format!("{ONE_LINE}fn (\n");
    assert_eq!(kept(&old_broken, &broken), all);
    // Outside a function body.
    let old = "const A: [u8; 2] = [1, 2];\nfn f() {}\n";
    let new = "const A: [u8; 3] = [\n    1,\n    2,\n    3,\n];\nfn f() {}\n";
    assert_eq!(kept(old, new), (vec![1, 2, 3, 4, 5], vec![1]));
}
