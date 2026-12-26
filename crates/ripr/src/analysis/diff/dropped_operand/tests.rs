#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]
use super::*;
use crate::analysis::parse_unified_diff;

/// Runs the comparison for a one-hunk edit of a whole file.
fn dropped(old: &str, new: &str, line: usize, seam: &str) -> Option<DroppedOperands> {
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{} +1,{} @@\n",
        old.lines().count(),
        new.lines().count()
    );
    for line in old.lines() {
        diff.push_str(&format!("-{line}\n"));
    }
    for line in new.lines() {
        diff.push_str(&format!("+{line}\n"));
    }
    let files = parse_unified_diff(&diff);
    dropped_operands(new, files.first()?, "same", line, seam)
}

#[test]
fn a_dropped_and_operand_is_named_with_the_values_that_separate_it() -> Result<(), String> {
    let old = "impl G {\n    pub fn same(&self, other: &G) -> bool {\n        self.glob == other.glob\n            && self.opts == other.opts\n    }\n}\n";
    let new = "impl G {\n    pub fn same(&self, other: &G) -> bool {\n        self.glob == other.glob\n    }\n}\n";
    let found = dropped(old, new, 3, "self.glob == other.glob").ok_or("not found")?;
    assert_eq!(
        found.note(),
        "the change dropped `self.opts == other.opts` from the `&&` condition: choose inputs where `self.opts == other.opts` is false and `self.glob == other.glob` is true"
    );
    Ok(())
}

#[test]
fn a_dropped_or_operand_swaps_the_values_and_a_middle_run_is_found() -> Result<(), String> {
    let found = dropped(
        "fn same(a: bool, b: bool, c: bool, d: bool) -> bool {\n    if a || b || c || d { true } else { false }\n}\n",
        "fn same(a: bool, b: bool, c: bool, d: bool) -> bool {\n    if a || d { true } else { false }\n}\n",
        2,
        "a || d",
    )
    .ok_or("not found")?;
    assert_eq!(found.op, "||");
    assert_eq!(found.dropped, ["b", "c"]);
    assert_eq!(found.kept_before, ["a"]);
    assert_eq!(found.kept_after, ["d"]);
    assert_eq!(
        found.choice(),
        "one of `b` and `c` is true and `a` is false and `d` is false or panics"
    );
    Ok(())
}

/// Review of #21895: `f(9, 0)` is the only input that tells these apart. The
/// old code skipped the division; the new one panics on it.
#[test]
fn an_operand_the_old_code_skipped_may_panic_now() -> Result<(), String> {
    let source =
        |condition: &str| format!("fn same(a: u32, b: u32) -> bool {{\n    {condition}\n}}\n");
    let found = dropped(
        &source("b != 0 && a / b > 2"),
        &source("a / b > 2"),
        2,
        "a / b > 2",
    )
    .ok_or("not found")?;
    assert_eq!(
        found.note(),
        "the change dropped `b != 0` from the `&&` condition: choose inputs where `b != 0` is false and `a / b > 2` is true or panics; the code before the change did not evaluate `a / b > 2` there"
    );
    Ok(())
}

/// Review of #21895: `max` holds an `x`, and `x > 9` starts with one, but
/// neither is the condition that lost an operand.
#[test]
fn a_gap_that_only_shares_a_name_with_the_condition_gets_no_note() {
    for other in ["max > 9", "x > 9"] {
        let source = |condition: &str| {
            format!(
                "fn same(max: u32, x: u32, y: bool) -> bool {{\n    let big = {other};\n    if {condition} {{ big }} else {{ false }}\n}}\n"
            )
        };
        let (old, new) = (source("x == 1 && y"), source("x == 1"));
        assert_eq!(dropped(&old, &new, 2, other), None, "{other}");
        assert!(dropped(&old, &new, 3, "x == 1").is_some(), "{other}");
    }
}

#[test]
fn any_other_edit_names_nothing() {
    let and = "fn same(a: u32, b: u32) -> bool {\n    a == 1 && b == 2\n}\n";
    for (why, old, new, seam) in [
        ("unchanged", and, and, "a == 1 && b == 2"),
        (
            "the kept operand moved too",
            and,
            "fn same(a: u32, b: u32) -> bool {\n    a == 3\n}\n",
            "a == 3",
        ),
        (
            "an operand was added",
            "fn same(a: u32, b: u32) -> bool {\n    a == 1\n}\n",
            and,
            "a == 1 && b == 2",
        ),
        (
            "the operator changed",
            "fn same(a: u32, b: u32) -> bool {\n    a == 1 || b == 2\n}\n",
            and,
            "a == 1 && b == 2",
        ),
        (
            "the stubbed gap is elsewhere in the owner",
            "fn same(a: u32, b: u32) -> bool {\n    let c = b > 9;\n    a == 1 && b == 2 || c\n}\n",
            "fn same(a: u32, b: u32) -> bool {\n    let c = b > 9;\n    a == 1 || c\n}\n",
            "b > 9",
        ),
    ] {
        assert_eq!(dropped(old, new, 2, seam), None, "{why}");
    }
}

#[test]
fn a_twin_owner_is_not_read_as_the_old_text() {
    // `B::same` always compared both fields and did not change; `A::same` is
    // new. Nothing was dropped.
    let b = "impl B {\n    fn same(&self, o: &B) -> bool {\n        self.x == o.x && self.y == o.y\n    }\n}\n";
    let new = format!(
        "impl A {{\n    fn same(&self, o: &B) -> bool {{\n        self.x == o.x\n    }}\n}}\n{b}"
    );
    assert_eq!(dropped(b, &new, 3, "self.x == o.x"), None);
}
