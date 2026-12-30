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
    kept_beside(old, new, &|_| false, &|_| false)
}

fn kept_beside(
    old: &str,
    new: &str,
    opaque_new: &dyn Fn(usize) -> bool,
    opaque_old: &dyn Fn(usize) -> bool,
) -> (Vec<usize>, Vec<usize>) {
    kept_in(&one_block(old, new), old, new, opaque_new, opaque_old)
}

fn kept_in(
    changed: &ChangedFile,
    old: &str,
    new: &str,
    opaque_new: &dyn Fn(usize) -> bool,
    opaque_old: &dyn Fn(usize) -> bool,
) -> (Vec<usize>, Vec<usize>) {
    assert!(!changed.added_lines.is_empty() && !changed.removed_lines.is_empty());
    let unchanged = unchanged_statement_lines(changed, new, old, opaque_new, opaque_old);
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

/// Which of two equal neighbours went is open, and no new line holds the
/// edit, so the statement stays whole; its neighbour that only moved does not.
#[test]
fn a_removed_call_leaves_its_statement_whole() {
    let old = "fn f(a: &str) -> String {\n    let out: String = a\n        .chars()\n        .rev()\n        .filter(|x| ok(x))\n        .collect();\n    out\n}\n";
    assert_eq!(kept(old, ONE_LINE), (vec![2], vec![2, 3, 4, 5, 6]));
    let old = "fn f(a: &str) -> String {\n    let out: String = a.chars().filter(|x| ok(x)).map(|x| up(x)).collect();\n    out\n}\n";
    let new = "fn f(a: &str) -> String {\n    let out: String = a\n        .chars()\n        .filter(|x| ok(x))\n        .collect();\n    out\n}\n";
    assert_eq!(kept(old, new), (vec![2, 3, 4, 5], vec![2]));
    // A second edit beside the removed call does not stand for both.
    let edited = new.replace("ok(x)", "no(x)");
    assert_eq!(kept(old, &edited), (vec![2, 3, 4, 5], vec![2]));
    let old = "fn f() {\n    let n = g(a, b);\n    h(n.b().c())\n}\n";
    let new = "fn f() {\n    let n = g(\n        a,\n        b,\n    );\n    h(\n        n.c(),\n    )\n}\n";
    assert_eq!(kept(old, new), (vec![6, 7, 8], vec![3]));
}

/// The `=>` line carries the finding of its arm (RIPR-SPEC-0122), so it stays
/// wherever in the arm the edit is. An arm that only moved keeps nothing.
#[test]
fn an_edit_in_a_wrapped_match_arm_keeps_the_arm_head() {
    let arms = |arms: &str| {
        format!("fn f(x: i32) -> i32 {{\n    match x {{\n{arms}        _ => 0,\n    }}\n}}\n")
    };
    let old = arms("        0 => 10,\n");
    assert_eq!(
        kept(&old, &arms("        0 =>\n            20,\n")),
        (vec![3, 4], vec![3])
    );
    assert_eq!(
        kept(&old, &arms("        1 =>\n            10,\n")),
        (vec![3], vec![3])
    );
    assert_eq!(
        kept(&old, &arms("        0 =>\n            10,\n")),
        (vec![], vec![])
    );
    // The body starts on the `=>` line, but the edit is below it.
    let block = arms("        0 => {\n            20\n        }\n");
    assert_eq!(
        kept(&arms("        0 => { 10 }\n"), &block),
        (vec![3, 4], vec![3])
    );
    let call = arms("        0 => g(\n            20,\n        ),\n");
    assert_eq!(
        kept(&arms("        0 => g(10),\n"), &call),
        (vec![3, 4], vec![3])
    );
    // The edit is in the pattern, above the `=>` line.
    let pattern = arms("        1\n        | 4\n        | 3 => 10,\n");
    assert_eq!(
        kept(&arms("        1 | 2 | 3 => 10,\n"), &pattern),
        (vec![4, 5], vec![3])
    );
    // Only the arm that holds the edit, however far down its body.
    let old = arms("        0 => a(),\n        1 => b().c(),\n");
    let new = arms(
        "        0 =>\n            a(),\n        1 =>\n            b()\n                .d()\n                .c(),\n",
    );
    assert_eq!(kept(&old, &new), (vec![5, 7], vec![]));
}

/// The added call shares its line with the calls that did not change.
#[test]
fn code_added_while_joining_lines_leaves_its_statement_whole() {
    let old = "fn f(a: &str) -> String {\n    let out: String = a\n        .chars()\n        .collect();\n    out\n}\n";
    assert_eq!(kept(old, ONE_LINE), (vec![2], vec![2, 3, 4]));
    // An edited step names its own old line.
    let old = "fn f(a: &str) -> String {\n    let out: String = a\n        .chars()\n        .filter(|x| no(x))\n        .collect();\n    out\n}\n";
    assert_eq!(kept(old, ONE_LINE), (vec![2], vec![4]));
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

/// The changed tokens sit only on lines the seeding loop skips, so leaving
/// out the rest of the statement would hide the edit.
#[test]
fn an_edit_that_seeds_nothing_itself_leaves_its_statement_whole() {
    for (old, new) in [
        // A `;` on a line of closers.
        ("g(a, 1)", "g(\n        a,\n        1,\n    );"),
        // `else` added before an unconditional block.
        (
            "if a > 0 { n += 1; } { n += 2; }",
            "if a > 0 {\n        n += 1;\n    } else {\n        n += 2;\n    }",
        ),
        // An attribute added, and one changed.
        (
            "g(a, b);",
            "#[cfg(any())]\n    g(\n        a,\n        b,\n    );",
        ),
        (
            "#[cfg(feature = \"a\")] g(a, b);",
            "#[cfg(\n        feature = \"b\"\n    )]\n    g(a, b);",
        ),
        // An import inside the body.
        (
            "use m::A as B; B",
            "use m::{\n        C as B,\n    };\n    B",
        ),
    ] {
        let old = format!("fn f() {{\n    {old}\n}}\n");
        let new = format!("fn f() {{\n    {new}\n}}\n");
        let changed = one_block(&old, &new);
        let all = changed.added_lines.iter().map(|line| line.line);
        let (added, removed) = kept(&old, &new);
        assert_eq!(added, all.collect::<Vec<_>>(), "{new}");
        assert_eq!(removed, vec![2], "{new}");
    }
}

#[test]
fn a_line_two_statements_share_is_kept_when_either_changed() {
    let old = "fn f() {\n    let n = g(a); h(n - b)\n}\n";
    let new = "fn f() {\n    let n = g(a);\n    h(n + b)\n}\n";
    assert_eq!(kept(old, new), (vec![3], vec![2]));
    let old = "fn f() {\n    v.push(a); v.push(b);\n}\n";
    let new = "fn f() {\n    v.push(\n        a); v.push(g(b));\n}\n";
    assert_eq!(kept(old, new), (vec![3], vec![2]));
    // The neighbour's edit seeds nothing itself: the block stays whole.
    let old = "fn f() {\n    use a::m;\n    m(a, b)\n}\n";
    let new = "fn f() {\n    use z::m;\n    m(\n        a,\n        b,\n    )\n}\n";
    assert_eq!(kept(old, new), (vec![2, 3, 4, 5, 6], vec![2, 3]));
}

#[test]
fn a_long_run_of_equal_tokens_is_cut_once() {
    // Reading every line of every window would take minutes here.
    let half = "0, ".repeat(20_000);
    let old = format!("fn f() {{\n    let v = [{half}0];\n}}\n");
    let new = format!("fn f() {{\n    let v = [{half}\n        {half}0];\n}}\n");
    let (added, removed) = kept(&old, &new);
    assert_eq!((added.len(), removed.len()), (1, 0));
}

#[test]
fn many_statements_on_one_line_are_read_in_one_pass() {
    // Searching every statement for every token would take minutes here.
    let half = "g(); ".repeat(10_000);
    let old = format!("fn f() {{\n    {half}{half}\n}}\n");
    let new = format!("fn f() {{\n    {half}\n    {half}\n    h();\n}}\n");
    assert_eq!(kept(&old, &new), (vec![4], vec![]));
}

#[test]
fn what_the_parser_cannot_settle_stays_probed() {
    let new = "fn f(a: &str) -> String {\n    let out: String = a\n        .chars()\n        .filter(|x| ok(x))\n        .flat_map(lower)\n        .collect();\n    out\n}\n";
    // A macro that reads tokens or position sits on one of the lines.
    let all = (vec![2, 3, 4, 5, 6], vec![2]);
    assert_eq!(
        kept_beside(ONE_LINE, new, &|line| line == 3, &|_| false),
        all
    );
    assert_eq!(
        kept_beside(ONE_LINE, new, &|_| false, &|line| line == 2),
        all
    );
    // Either file fails to parse.
    let broken = format!("{new}fn (\n");
    let old_broken = format!("{ONE_LINE}fn (\n");
    assert_eq!(
        kept_in(
            &one_block(ONE_LINE, new),
            &old_broken,
            new,
            &|_| false,
            &|_| false
        ),
        all
    );
    assert_eq!(
        kept_in(
            &one_block(ONE_LINE, new),
            ONE_LINE,
            &broken,
            &|_| false,
            &|_| false
        ),
        all
    );
    // Outside a function body.
    let old = "const A: [u8; 2] = [1, 2];\nfn f() {}\n";
    let new = "const A: [u8; 3] = [\n    1,\n    2,\n    3,\n];\nfn f() {}\n";
    assert_eq!(kept(old, new), (vec![1, 2, 3, 4, 5], vec![1]));
}
