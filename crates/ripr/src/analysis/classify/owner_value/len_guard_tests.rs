#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_value"))]
//! #19534 residual (let-guard shape): the rebuilt-parameter length-guard
//! reading of the closed guard-return pin (RIPR-SPEC-0197). Distinct from
//! the rebuilt-parameter equality guard: here the changed return sits
//! behind `p.len() < K || q.len() < K`, after the exact whitespace-strip
//! rebuild `let`s of strsim's `sorensen_dice`.

use super::*;

const SORENSEN_LEN: &str = "pub fn sorensen_dice(a: &str, b: &str) -> f64 {\n    let a: String = a.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    if a.len() < 2 || b.len() < 2 {\n        return 0.99;\n    }\n    0.5\n}\n";

fn sorensen_len_change() -> Option<ClosedChange> {
    ClosedChange::read(SORENSEN_LEN, "sorensen_dice", 4, "        return 0.0;")
}

#[test]
fn a_len_guard_return_discriminates_only_where_the_rebuilt_lengths_take_it() {
    let change = sorensen_len_change();
    assert!(change.is_some(), "premise: both versions read");
    let Some(change) = change else { return };
    assert!(change.reads_strings());
    let pin =
        |call: &str, expected: &str| change.pin_discriminates("sorensen_dice", call, expected);
    // A rebuilt length below 2 takes the guard in both versions.
    assert!(pin("sorensen_dice(\"a\", \"abc\")", "0.0"));
    assert!(pin("sorensen_dice(\"a\", \"abc\")", "0.99"));
    assert!(pin("sorensen_dice(\"\", \"abc\")", "0.0"));
    // The rebuilt value decides, not the raw literal: "a " rebuilds to
    // "a" (byte length 1), though the raw literal's length is 2.
    assert!(pin("sorensen_dice(\"a \", \"abc\")", "0.0"));
    // Both rebuilt lengths reach 2: the opaque tail answers, no evidence.
    assert!(!pin("sorensen_dice(\"ab\", \"abc\")", "0.0"));
    assert!(!pin("sorensen_dice(\"a b\", \"abc\")", "0.0"));
    // `String::len` is a byte length: "é" is 2 bytes, so the guard is not
    // taken even though it is one char.
    assert!(!pin("sorensen_dice(\"é\", \"abc\")", "0.0"));
    // Neither version returns it.
    assert!(!pin("sorensen_dice(\"a\", \"abc\")", "0.5"));
    // Arguments the reading does not read.
    for call in [
        "sorensen_dice(e, e)",
        "sorensen_dice(\"a\")",
        "sorensen_dice(\"a\", \"a\", \"a\")",
        "sorensen_dice(r\"a\", \"a\")",
    ] {
        assert!(!pin(call, "0.0"), "{call}");
    }
    // The two float versions are also read for a tolerance pin.
    assert_eq!(
        change.guard_float_returns("sorensen_dice", "sorensen_dice(\"a\", \"abc\")"),
        Some((0.0, 0.99))
    );
    assert_eq!(
        change.guard_float_returns("sorensen_dice", "sorensen_dice(\"ab\", \"abc\")"),
        None
    );
}

#[test]
fn a_len_guard_owner_outside_the_grammar_is_not_credited() {
    let changed = "        return 0.0;";
    for (what, source) in [
        (
            "keeping-whitespace rebuild",
            "pub fn f(a: &str, b: &str) -> f64 {\n    let a: String = a.chars().filter(|&x| char::is_whitespace(x)).collect();\n    let b: String = b.chars().filter(|&x| char::is_whitespace(x)).collect();\n    if a.len() < 2 || b.len() < 2 {\n        return 0.99;\n    }\n    0.5\n}\n",
        ),
        (
            "statement before rebuilds",
            "pub fn f(a: &str, b: &str) -> f64 {\n    let _p = 1;\n    let a: String = a.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    if a.len() < 2 || b.len() < 2 {\n        return 0.99;\n    }\n    0.5\n}\n",
        ),
        (
            "receiver is not the bound parameter",
            "pub fn f(a: &str, b: &str) -> f64 {\n    let a: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    if a.len() < 2 || b.len() < 2 {\n        return 0.99;\n    }\n    0.5\n}\n",
        ),
        (
            "bitwise negation of a length comparison",
            "pub fn f(a: &str, b: &str) -> f64 {\n    let a: String = a.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    if !a.len() < 2 || b.len() < 2 {\n        return 0.99;\n    }\n    0.5\n}\n",
        ),
        (
            "equality guard is the param-eq lane, not this one",
            "pub fn f(a: &str, b: &str) -> f64 {\n    let a: String = a.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    if a == b {\n        return 0.99;\n    }\n    0.5\n}\n",
        ),
    ] {
        let Some(line) = source.lines().position(|line| line.contains("return 0.99")) else {
            return;
        };
        let read = ClosedChange::read(source, "f", line, changed);
        assert!(
            read.is_none_or(|change| !change.pin_discriminates("f", "f(\"a\", \"abc\")", "0.0")),
            "{what}"
        );
    }
}
