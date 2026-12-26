#![cfg(not(ripr_lib_test_skip = "analysis::classify::removed_owner_lines"))]

use super::removes_only_inert_lines;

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
        assert!(removes_only_inert_lines(lines, OWNER), "{lines:?}");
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
        // No whole statement, or no tail.
        &["if self.0 == 10 {", "self.0 > 10"],
        &["return self.0 > 10;"],
        &[],
    ] {
        assert!(!removes_only_inert_lines(lines, OWNER), "{lines:?}");
    }
}

#[test]
fn a_removed_let_that_a_kept_tail_line_reads_is_not_inert() {
    let owner = "fn over(limit: u64, x: u64) -> bool {\n    limit\n        <= x\n}";
    let removed = ["let limit = limit + 1;", "* x"];
    assert!(removes_only_inert_lines(&removed, OWNER));
    assert!(!removes_only_inert_lines(&removed, owner));
}
