#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_value"))]
//! #19534 (tolerance macros): the pair of float values a closed guard return
//! stands for on a call's literal arguments (RIPR-SPEC-0197).

use super::*;

fn owner(returns: &str, lit: &str, tail: &str) -> String {
    format!(
        "pub fn f(a: &str, b: &str) -> {returns} {{\n    if a.is_empty() && b.is_empty() {{\n        return {lit};\n    }}\n    {tail}\n}}\n"
    )
}

fn change(returns: &str, (old, new): (&str, &str)) -> Option<ClosedChange> {
    ClosedChange::read(
        &owner(returns, new, "dist(a, b)"),
        "f",
        2,
        &format!("        return {old};"),
    )
}

/// The `f64` owner both readings share: the pair is the two returned literals.
#[test]
fn a_taken_guard_stands_for_both_returned_floats() {
    let change = change("f64", ("1.0", "0.25"));
    assert!(change.is_some(), "premise: both versions read as guards");
    let Some(change) = change else {
        return;
    };
    assert_eq!(
        change.guard_float_returns("f", "f(\"\", \"\")"),
        Some((1.0, 0.25))
    );
    // The guard is skipped, so the opaque tail answers: no evidence.
    assert_eq!(change.guard_float_returns("f", "f(\"a\", \"\")"), None);
    // Arguments the reading does not take as literals, or another callee.
    for call in [
        "f(x, \"\")",
        "f(\"\")",
        "g(\"\", \"\")",
        "f(\"\", \"\", \"\")",
    ] {
        assert_eq!(change.guard_float_returns("f", call), None, "{call}");
    }
}

/// Only an owner declared `-> f64` is read: a literal's width is its type's.
#[test]
fn a_float_return_of_another_width_is_not_read() {
    let change = change("f64", ("1.0", "0.25"));
    assert!(change.is_some(), "premise: both versions read as guards");
    let Some(mut change) = change else {
        return;
    };
    assert!(change.guard_float_returns("f", "f(\"\", \"\")").is_some());
    for returns in ["f32", "i32"] {
        change.after.returns = Some(returns.to_string());
        assert_eq!(change.guard_float_returns("f", "f(\"\", \"\")"), None);
    }
    change.after.returns = Some("f64".to_string());
    change.before.returns = Some("f32".to_string());
    assert_eq!(change.guard_float_returns("f", "f(\"\", \"\")"), None);
}

/// Both versions must leave through the same guard: a pair read across two
/// different exits is not one change.
#[test]
fn versions_that_leave_through_different_exits_are_not_a_pair() {
    let read = |definition: &str, line: usize, old: &str| {
        ClosedChange::read(definition, "r", line, &format!("        return {old};"))
    };
    let one = read(
        "pub fn r(n: u32, d: u32) -> f64 {\n    if d == 0 {\n        return 0.25;\n    }\n    helper(n)\n}\n",
        2,
        "1.0",
    );
    let other = read(
        "pub fn r(n: u32, d: u32) -> f64 {\n    if n > 5 {\n        return 0.5;\n    }\n    if d == 0 {\n        return 0.25;\n    }\n    helper(n)\n}\n",
        5,
        "1.0",
    );
    assert!(one.is_some() && other.is_some(), "premise: both read");
    let (Some(one), Some(other)) = (one, other) else {
        return;
    };
    let call = "r(3, 0)";
    assert_eq!(one.guard_float_returns("r", call), Some((1.0, 0.25)));
    assert_eq!(other.guard_float_returns("r", call), Some((1.0, 0.25)));
    let mixed = ClosedChange {
        before: one.before,
        after: other.after,
        changed_line: None,
        definition: None,
    };
    assert_eq!(mixed.guard_float_returns("r", call), None);
}
