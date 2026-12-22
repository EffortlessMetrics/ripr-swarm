#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_value"))]
//! #19534 residual: the rebuilt-parameter-equality reading of the closed
//! guard-return pin (RIPR-SPEC-0197).

use super::*;

const SORENSEN: &str = "pub fn sorensen_dice(a: &str, b: &str) -> f64 {\n    let a: String = a.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    if a == b {\n        return 0.99;\n    }\n    if a.len() < 2 || b.len() < 2 {\n        return 0.0;\n    }\n    0.5\n}\n";

fn sorensen_change() -> Option<ClosedChange> {
    ClosedChange::read(SORENSEN, "sorensen_dice", 4, "        return 1.0;")
}

#[test]
fn a_param_eq_return_discriminates_only_where_the_rebuilt_literals_are_equal() {
    let change = sorensen_change();
    assert!(change.is_some(), "premise: both versions read");
    let Some(change) = change else { return };
    assert!(change.reads_strings());
    assert!(change.reads_param_eq());
    let pin =
        |call: &str, expected: &str| change.pin_discriminates("sorensen_dice", call, expected);
    // Identical literals rebuild to equal values.
    assert!(pin("sorensen_dice(\"a\", \"a\")", "1.0"));
    assert!(pin("sorensen_dice(\"a\", \"a\")", "0.99"));
    assert!(pin("sorensen_dice(\"\", \"\")", "1.0"));
    // Literals that differ only in whitespace rebuild to equal values.
    assert!(pin(
        "sorensen_dice(\"apple event\", \"apple    event\")",
        "1.0"
    ));
    // A unicode whitespace difference rebuilds away too.
    assert!(pin("sorensen_dice(\"a\u{00a0}b\", \"ab\")", "1.0"));
    // Distinct literals take the live route: no evidence from this guard.
    assert!(!pin("sorensen_dice(\"a\", \"b\")", "1.0"));
    assert!(!pin("sorensen_dice(\"ab\", \"a c\")", "1.0"));
    // Neither version returns it.
    assert!(!pin("sorensen_dice(\"a\", \"a\")", "0.5"));
    // Arguments the reading does not read.
    for call in [
        "sorensen_dice(e, e)",
        "sorensen_dice(\"a\")",
        "sorensen_dice(\"a\", \"a\", \"a\")",
        "sorensen_dice(r\"a\", \"a\")",
    ] {
        assert!(!pin(call, "1.0"), "{call}");
    }
    // The two float versions are also read for a tolerance pin.
    assert_eq!(
        change.guard_float_returns("sorensen_dice", "sorensen_dice(\"a\", \"a\")"),
        Some((1.0, 0.99))
    );
    assert_eq!(
        change.guard_float_returns("sorensen_dice", "sorensen_dice(\"a\", \"b\")"),
        None
    );
}

#[test]
fn a_param_eq_owner_outside_the_grammar_is_not_credited() {
    let changed = "        return 1.0;";
    for (what, source) in [
        (
            "no rebuild",
            "pub fn f(a: &str, b: &str) -> f64 {\n    if a == b {\n        return 0.99;\n    }\n    0.5\n}\n",
        ),
        (
            "one rebuild only",
            "pub fn f(a: &str, b: &str) -> f64 {\n    let a: String = a.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    if a == b {\n        return 0.99;\n    }\n    0.5\n}\n",
        ),
        (
            "keeping-whitespace rebuild",
            "pub fn f(a: &str, b: &str) -> f64 {\n    let a: String = a.chars().filter(|&x| char::is_whitespace(x)).collect();\n    let b: String = b.chars().filter(|&x| char::is_whitespace(x)).collect();\n    if a == b {\n        return 0.99;\n    }\n    0.5\n}\n",
        ),
        (
            "statement before rebuilds",
            "pub fn f(a: &str, b: &str) -> f64 {\n    let _p = 1;\n    let a: String = a.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    if a == b {\n        return 0.99;\n    }\n    0.5\n}\n",
        ),
        (
            "self equality",
            "pub fn f(a: &str, b: &str) -> f64 {\n    let a: String = a.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    if a == a {\n        return 0.99;\n    }\n    0.5\n}\n",
        ),
        (
            "receiver is not the bound parameter",
            "pub fn f(a: &str, b: &str) -> f64 {\n    let a: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    let b: String = b.chars().filter(|&x| !char::is_whitespace(x)).collect();\n    if a == b {\n        return 0.99;\n    }\n    0.5\n}\n",
        ),
    ] {
        let line = source
            .lines()
            .position(|line| line.contains("return 0.99"))
            .expect("fixture return line");
        let read = ClosedChange::read(source, "f", line, changed);
        assert!(
            read.is_none_or(|change| !change.reads_param_eq()
                || !change.pin_discriminates("f", "f(\"a\", \"a\")", "1.0")),
            "{what}"
        );
    }
}
