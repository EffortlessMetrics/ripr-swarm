#![cfg(not(ripr_lib_test_skip = "analysis::classify::removed_owner_lines"))]

use super::{old_tail_after_inert_lines, one_line_text};

/// The old tail of `removed` on one line, or `None` when it is not read.
fn old_tail(removed: &[&str], owner: &str) -> Option<String> {
    old_tail_after_inert_lines(removed, owner).and_then(|tail| one_line_text(&tail))
}

const OWNER: &str = "fn big(&self) -> bool {\n    self.0 >= 10\n}";

#[test]
fn lines_that_cannot_decide_the_return_are_inert() {
    for lines in [
        &["self.0 > 10"][..],
        &["", "self.0 > 10"],
        &["self.0", "    > 10"],
        &["// ten is not big", "", "self.0 > 10"],
        &["println!(\"checking {}\", self.0);", "self.0 > 10"],
        &["log::debug!(\"checking\");", "self.0 > 10"],
        &["let unused = self.0 + 1;", "self.0 > 10"],
    ] {
        assert_eq!(
            old_tail(lines, OWNER).as_deref(),
            Some("self.0 > 10"),
            "{lines:?}"
        );
    }
}

#[test]
fn lines_that_may_decide_the_return_are_not_inert() {
    for lines in [
        &["if self.0 == 10 {", "return true;", "}", "self.0 > 10"][..],
        &["let q = self.0 + 1;", "q > 10"],
        &["let q = self.0 + 1;", "format!(\"{q}\")"],
        &["let next = self.bump();", "self.0 > 10"],
        &["let part = 10 / self.0;", "self.0 > 10"],
        &["let first = parse(text)?;", "self.0 > 10"],
        &[
            "let Some(value) = self.1 else { return true };",
            "self.0 > 10",
        ],
        &["self.0 += 1;", "self.0 > 10"],
        &["println!(\"{}\", self.bump());", "self.0 > 10"],
        // A bare level macro may be any macro.
        &["debug!(\"checking\");", "self.0 > 10"],
        &["assert!(self.0 != 10);", "self.0 > 10"],
        // The old tail's value is not evaluated.
        &["if self.0 == 10 {", "true", "} else {", "self.0 > 10", "}"],
        &["match self.0 {", "10 => true,", "_ => self.0 > 10,", "}"],
        &["{", "let q = self.0 + 1;", "q > 10", "}"],
        &["(|| {", "self.0 > 10", "})()"],
        // No whole statement, or no tail.
        &["if self.0 == 10 {", "self.0 > 10"],
        &["return self.0 > 10;"],
        &[],
    ] {
        assert_eq!(old_tail(lines, OWNER), None, "{lines:?}");
    }
}

#[test]
fn a_removed_let_that_a_kept_tail_line_reads_is_not_inert() {
    let owner = "fn over(limit: u64, x: u64) -> bool {\n    limit\n        <= x\n}";
    let removed = ["let limit = limit + 1;", "* x"];
    assert_eq!(old_tail(&removed, OWNER).as_deref(), Some("* x"));
    assert_eq!(old_tail(&removed, owner), None);
}

#[test]
fn an_old_tail_is_written_on_one_line() {
    for (lines, expected) in [
        (
            &[
                "if n == 4 {",
                "    12 // four",
                "} else {",
                "    n * 2",
                "}",
            ][..],
            Some("if n == 4 { 12 } else { n * 2 }"),
        ),
        (&["(n * 2)", "    .max(12)"], Some("(n * 2).max(12)")),
        // One line cannot hold a string that spans lines.
        (&["\"a", "b\""], None),
    ] {
        assert_eq!(old_tail(lines, OWNER).as_deref(), expected, "{lines:?}");
    }
}
