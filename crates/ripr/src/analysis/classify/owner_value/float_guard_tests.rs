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
    };
    assert_eq!(mixed.guard_float_returns("r", call), None);
}

/// #20058: `assert_eq!` on a float pin must answer the same at `f32` width.
fn holds_at_f32(pinned: &str, after: &str, before: &str) -> Option<bool> {
    let lit = |text: &str| {
        let (negative, digits) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        float_bits(digits, negative).map(|bits| Outcome::Lit(Lit::Float(bits)))
    };
    Some(float_pin_holds_at_f32(
        &lit(pinned)?,
        &lit(after)?,
        &lit(before)?,
    ))
}

#[test]
fn a_float_pin_must_tell_the_versions_apart_at_f32_width() {
    // Distinct at both widths.
    assert_eq!(holds_at_f32("1.0", "0.0", "1.0"), Some(true));
    assert_eq!(holds_at_f32("1.5", "1.5", "1.25"), Some(true));
    // One value at `f32`: the pin equals both versions there.
    assert_eq!(holds_at_f32("1.0", "1.00000001", "1.0"), Some(false));
    assert_eq!(holds_at_f32("1.00000001", "1.00000001", "1.0"), Some(false));
    // Below the smallest `f32` subnormal: `-0.0`, equal to `0.0`.
    assert_eq!(holds_at_f32("0.0", "0.0", "-1e-50"), Some(false));
    // Outside `f32` range, and an exact `f32` rounding tie.
    assert_eq!(holds_at_f32("1e300", "1e300", "1.0"), Some(false));
    assert_eq!(
        holds_at_f32("1.0", "1.000000059604644775390625", "1.0"),
        Some(false)
    );
    // Other outcome kinds are not this rule's.
    assert!(float_pin_holds_at_f32(
        &Outcome::Plain(1),
        &Outcome::Plain(1),
        &Outcome::Plain(2)
    ));
}
