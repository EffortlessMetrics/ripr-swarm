#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::probes"))]
use super::{condition_of_single_head, old_condition_for_edit, same_leading_identifier};

/// The pairing needs both lines: the new line's one head must hold
/// `after` as its condition.
#[test]
fn pairs_the_old_condition_only_when_the_new_head_holds_the_changed_predicate() {
    let old = "if total >= 100 { total - 10 } else { total }";
    assert_eq!(
        old_condition_for_edit(
            "if total > 200 { total - 25 } else { total }",
            "total > 200",
            old
        )
        .as_deref(),
        Some("total >= 100")
    );
    for (new_line, after, before) in [
        // The branch body gained the comparison; the guard is unchanged.
        (
            "if total > 5 { (total > 100) as i32 } else { 1 }",
            "total > 100",
            "if total > 5 { total - 10 } else { 0 }",
        ),
        // Only the arms changed: the condition is not its own old side.
        (
            "if a > b { b } else { a }",
            "a > b",
            "if a > b { a } else { b }",
        ),
        // A nested head on either line.
        (
            "if s.outer_ready() { consume(if s.inner() { 1 } else { 2 }) } else { 0 }",
            "s.outer_ready()",
            "if s.outer() { consume(if s.inner() { 1 } else { 3 }) } else { 0 }",
        ),
        // `before` already cut, or `after` a whole line.
        ("if total > 200 { a }", "total > 200", "total >= 100"),
        (
            "if total > 200 { total - 25 } else { total }",
            "if total > 200 { total - 25 } else { total }",
            old,
        ),
        // The new condition names something else first.
        (
            "if limit > 200 { total - 25 } else { total }",
            "limit > 200",
            old,
        ),
    ] {
        assert_eq!(
            old_condition_for_edit(new_line, after, before),
            None,
            "{before} -> {new_line}"
        );
    }
}

#[test]
fn pairs_only_conditions_that_start_with_the_same_identifier() {
    assert!(same_leading_identifier("total >= 100", "total > 200"));
    assert!(same_leading_identifier("!ready", "ready"));
    assert!(!same_leading_identifier("enabled", "total >= 200"));
    // A literal is not a name.
    assert!(!same_leading_identifier("\"total\" == a", "total > 1"));
    assert!(!same_leading_identifier("1 > 0", "2 > 0"));
}

#[test]
fn reads_the_condition_of_the_only_head_on_the_line() {
    for (line, condition) in [
        (
            "if total >= 100 { total - 10 } else { total }",
            "total >= 100",
        ),
        ("if total >= 100 {", "total >= 100"),
        ("} else if n >= 1 { a }", "n >= 1"),
        ("'outer: while n >= 1 { n -= 1 }", "n >= 1"),
        (
            "let fee = if amount > limit(1, 2) { 3 } else { 4 };",
            "amount > limit(1, 2)",
        ),
        (
            "if v.iter().any(|x| { *x > 1 }) { a }",
            "v.iter().any(|x| { *x > 1 })",
        ),
        ("if s == \"{\" { a } // if b {", "s == \"{\""),
        ("if é >= ü { a }", "é >= ü"),
        ("if ready()? { a }", "ready()?"),
        ("if c == '{' { a }", "c == '{'"),
        ("if key == [0; 4] { a }", "key == [0; 4]"),
        ("if ready { println!(\"go\") }", "ready"),
    ] {
        assert_eq!(condition_of_single_head(line), Some(condition), "{line}");
    }
}

#[test]
fn refuses_a_line_whose_condition_is_not_established() {
    for line in [
        // Two heads: which one changed is not established.
        "if a > 1 { 1 } else if b > 2 { 2 } else { 3 }",
        // A struct pattern or let chain: the first brace may be a pattern.
        "if let Shape { side } = shape { side }",
        "while let Some(x) = it.next() { x }",
        "if a > 1 && let Some(b) = c { b }",
        // A match guard is not a block head.
        "x if a > 1 => S { f: 2 },",
        "x if a > 1 => { 2 }",
        // A block expression inside the condition.
        "if unsafe { ready() } { a }",
        "if match k { 1 => true, _ => false } { a }",
        "if a == { b } { c }",
        // A comparison in a branch body or before the head may be the
        // probe instead of the head's condition.
        "if enabled { total > 100 } else { false }",
        "if total > 5 { (total > 100) as u32 } else { 0 }",
        "if enabled { !done } else { false }",
        "if enabled { a == b } else { false }",
        "if n > 1 { v.retain(|x| x.ok) } else { v.retain(|x| x.ok || x.new) }",
        "let ok = a && if b >= 1 { c } else { d };",
        // A comment between the condition and the brace.
        "if a == /* b */ { c } { d }",
        // No head, or a head only inside brackets.
        "total >= 100",
        "call(if a > 1 { 1 } else { 2 })",
        // A second head nested in a call argument of the branch body.
        "if s.outer() { consume(if s.inner() { 1 } else { 2 }) } else { 0 }",
        "if s.outer() { v[if s.inner() { 1 } else { 2 }] } else { 0 }",
        "S { a: 1 }",
    ] {
        assert_eq!(condition_of_single_head(line), None, "{line}");
    }
}
