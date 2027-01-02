//! #20206: in `if flag || price >= 100` the comparison decides the result
//! only when `flag` is false. A boundary test that passes `flag = true`
//! takes the branch on either version of a `>` to `>=` edit, so it must not
//! read `exposed`; the same call with `flag = false` tells the versions
//! apart and keeps `exposed`.
//!
//! The reading only withholds, and only when every call of the owner in the
//! workspace gives the guards and the compared value as literals, in place
//! or through one immutable `let`; any other shape keeps the verdict it had.
//! An edit that also changes a guard is read the same way, by comparing the
//! whole old and new condition for each call.
//!
//! The owner is `pub fn cut(price: u32, flag: bool) -> u32` with one `if`
//! whose condition each case gives as its old and new text. Every case
//! writes a small crate with one integration test and reads the predicate
//! finding through `check_workspace`.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-guarded-disjunction-boundary-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn predicate_class(owner: &str, old: &str, new: &str, test_body: &str) -> Result<String, String> {
    predicate_class_beside(owner, old, new, test_body, &[])
}

/// As `predicate_class`, with more files written into the crate.
fn predicate_class_beside(
    owner: &str,
    old: &str,
    new: &str,
    test_body: &str,
    beside: &[(&str, &str)],
) -> Result<String, String> {
    predicate_of(classes_beside(owner, old, new, test_body, beside)?)
}

fn predicate_of(findings: Vec<(String, String)>) -> Result<String, String> {
    let predicate = findings.iter().find(|(family, _)| family == "predicate");
    predicate
        .map(|(_, class)| class.clone())
        .ok_or_else(|| format!("no predicate finding: {findings:?}"))
}

/// The family and the class of every finding of the change.
fn classes_beside(
    owner: &str,
    old: &str,
    new: &str,
    test_body: &str,
    beside: &[(&str, &str)],
) -> Result<Vec<(String, String)>, String> {
    let before = owner.replace("COND", old);
    let after = owner.replace("COND", new);
    let changed = before
        .lines()
        .zip(after.lines())
        .enumerate()
        .find(|(_, (was, is))| was != is)
        .ok_or("the edit changes no line")?;
    let (at, (was, is)) = changed;
    let line = at + 1;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{was}\n+{is}\n"
    );
    classes_of(&after, &diff, test_body, beside)
}

/// The findings for the crate whose library is `after`.
fn classes_of(
    after: &str,
    diff: &str,
    test_body: &str,
    beside: &[(&str, &str)],
) -> Result<Vec<(String, String)>, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), after).map_err(|error| error.to_string())?;
    std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(
        scratch.0.join("tests/t.rs"),
        format!("#[test]\nfn t() {{\n    {test_body}\n}}\n"),
    )
    .map_err(|error| error.to_string())?;
    for (path, text) in beside {
        let path = scratch.0.join(path);
        let parent = path.parent().ok_or("a file needs a directory")?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    Ok(json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .map(|finding| {
            (
                text(&finding["probe"]["family"]),
                text(&finding["classification"]),
            )
        })
        .collect())
}

const IF_OWNER: &str = "pub fn cut(price: u32, flag: bool) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";

const ELSE_IF_OWNER: &str = "pub fn cut(price: u32, flag: bool) -> u32 {\n    if price == 7 {\n        3\n    } else if COND {\n        1\n    } else {\n        2\n    }\n}\n";

const HELPER_OWNER: &str = "pub fn even(x: u32) -> bool {\n    x % 2 == 0\n}\n\npub fn cut(price: u32, flag: bool) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";

const PRODUCTION_CALL_OWNER: &str = "pub fn cut(price: u32, flag: bool) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n\npub fn member() -> u32 {\n    cut(100, true)\n}\n";

const CONST_BELOW_OWNER: &str = "pub fn cut(price: u32, flag: bool) -> u32 {\n    if COND {\n        return 1;\n    } else {\n        return 2;\n    }\n    #[allow(non_upper_case_globals)]\n    const flag: bool = true;\n}\n";

const IMPORT_BELOW_OWNER: &str = "mod m {\n    pub const flag: bool = true;\n}\n\npub fn cut(price: u32, flag: bool) -> u32 {\n    if COND {\n        return 1;\n    } else {\n        return 2;\n    }\n    use m::flag;\n}\n";

const FALSE_BELOW_OWNER: &str = "pub fn cut(price: u32, flag: bool) -> u32 {\n    if COND {\n        return 1;\n    } else {\n        return 2;\n    }\n    #[allow(non_upper_case_globals)]\n    const flag: bool = false;\n}\n";

// The `let` writes the parameter's U+00E9 as `e` and U+0301, one name in Rust.
const RESPELLED_SHADOW_OWNER: &str = "pub fn cut(price: u32, \u{e9}: bool) -> u32 {\n    let e\u{301} = false;\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";

// The same, below a comment whose brace and quote are not code.
const BRACE_COMMENT_SHADOW_OWNER: &str = "pub fn cut(price: u32, \u{e9}: bool) -> u32 // {5\" pipe}\n{\n    let e\u{301} = false;\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";

// Text outside ASCII before the condition that is not code.
const ACCENTED_COMMENT_OWNER: &str = "pub fn cut(price: u32, \u{e9}: bool) -> u32 {\n    // caf\u{e9}\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";

const UNRELATED_PARAMETER_OWNER: &str = "pub fn cut(price: u32, flag: bool, other: u32) -> u32 {\n    if COND {\n        return 1;\n    }\n    const EXTRA: u32 = 2;\n    let _ = other;\n    EXTRA\n}\n";

/// `(owner, old condition, new condition, test body)`.
type Case = (&'static str, &'static str, &'static str, &'static str);

fn expect_class(cases: &[Case], expected: &str) -> Result<(), String> {
    for (owner, old, new, test_body) in cases {
        let class = predicate_class(owner, old, new, test_body)?;
        if class != expected {
            return Err(format!(
                "expected {expected} for `{old}` to `{new}` with `{test_body}`, found {class}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_boundary_call_another_operand_decides_is_not_exposed() -> Result<(), String> {
    // Each call makes another `||` operand true, so the branch is taken on
    // both versions and the comparison at 100 is never what decides.
    expect_class(
        &[
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "assert_eq!(app::cut(100, true), 1);",
            ),
            (
                IF_OWNER,
                "price > 100 || flag",
                "price >= 100 || flag",
                "assert_eq!(app::cut(100, true), 1);",
            ),
            (
                IF_OWNER,
                "!flag || price > 100",
                "!flag || price >= 100",
                "assert_eq!(app::cut(100, false), 1);",
            ),
            (
                IF_OWNER,
                "flag || price < 100",
                "flag || price <= 100",
                "assert_eq!(app::cut(100, true), 1);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "assert_eq!(app::cut(100, true), 1);\n    assert_eq!(app::cut(99, false), 2);",
            ),
            // A name in a position the condition does not use changes nothing.
            (
                UNRELATED_PARAMETER_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let other = 5;\n    assert_eq!(app::cut(100, true, other), 1);",
            ),
        ],
        "infection_unknown",
    )
}

#[test]
fn a_boundary_call_the_comparison_decides_stays_exposed() -> Result<(), String> {
    // Every other operand is false, so the result is the comparison's: 2
    // before the edit and 1 after it.
    expect_class(
        &[
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "assert_eq!(app::cut(100, false), 1);",
            ),
            (
                IF_OWNER,
                "price > 100 || flag",
                "price >= 100 || flag",
                "assert_eq!(app::cut(100, false), 1);",
            ),
            (
                IF_OWNER,
                "!flag || price > 100",
                "!flag || price >= 100",
                "assert_eq!(app::cut(100, true), 1);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let flag = false;\n    assert_eq!(app::cut(100, flag), 1);",
            ),
        ],
        "exposed",
    )
}

#[test]
fn a_let_bound_guard_is_read_as_its_literal() -> Result<(), String> {
    // Each `let` gives the call the value `true`, so the guard takes the
    // branch on both versions, as it does when spelled in the call.
    expect_class(
        &[
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let flag = true;\n    assert_eq!(app::cut(100, flag), 1);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let price = 100;\n    let flag = true;\n    assert_eq!(app::cut(price, flag), 1);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let on = true;\n    let flag = on;\n    assert_eq!(app::cut(100, flag), 1);",
            ),
            // Text outside ASCII in a comment or a string is not code.
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let flag = true; // caf\u{e9}\n    assert_eq!(app::cut(100, flag), 1, \"caf\u{e9}\");",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let flag: bool = true;\n    let got = app::cut(100, flag);\n    assert_eq!(got, 1);",
            ),
        ],
        "infection_unknown",
    )
}

#[test]
fn a_let_bound_guard_that_may_be_false_stays_exposed() -> Result<(), String> {
    // Each of these reaches the call with `flag` false, so it tells the
    // versions apart: a `false` literal, a shadowing `let`, a reassigned
    // binding, a pattern, a loop variable, and a second call beside the bound one.
    // In the last the owner's own constant shadows its parameter.
    expect_class(
        &[
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let flag = false;\n    assert_eq!(app::cut(100, flag), 1);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let flag = true;\n    let flag = !flag;\n    assert_eq!(app::cut(100, flag), 1);",
            ),
            // Rust also reads U+2028 as a blank, so this `let` shadows the first.
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let flag = true;\n    let\u{2028}flag\u{2028}= false;\n    assert_eq!(app::cut(100, flag), 1);",
            ),
            // One name in Rust: U+00E9, and `e` followed by U+0301.
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let \u{e9} = true;\n    let e\u{301} = false;\n    assert_eq!(app::cut(100, \u{e9}), 1);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let mut flag = true;\n    assert!(flag);\n    flag = false;\n    assert_eq!(app::cut(100, flag), 1);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let (flag, other) = (false, true);\n    assert_eq!(app::cut(100, flag), 1);\n    assert!(other);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "for flag in [true, false] { assert_eq!(app::cut(100, flag), 1); }",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let flag = true;\n    assert_eq!(app::cut(100, flag), 1);\n    assert_eq!(app::cut(100, false), 1);",
            ),
            (
                FALSE_BELOW_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let flag = true;\n    assert_eq!(app::cut(100, flag), 1);",
            ),
        ],
        "exposed",
    )
}

#[test]
fn a_let_in_another_test_on_the_same_line_is_not_read() -> Result<(), String> {
    // The deciding call sits in `u`; the `let flag = true;` before it on the
    // line belongs to `v`.
    let class = predicate_class_beside(
        IF_OWNER,
        "flag || price > 100",
        "flag || price >= 100",
        "assert_eq!(app::cut(99, false), 2);",
        &[(
            "tests/u.rs",
            "#[test] fn v() { let flag = true; assert!(flag); } #[test] fn u() { let flag = false; assert_eq!(app::cut(100, flag), 1); }\n",
        )],
    )?;
    if class != "exposed" {
        return Err(format!("expected exposed, found {class}"));
    }
    Ok(())
}

#[test]
fn a_let_a_glob_import_may_shadow_is_not_read() -> Result<(), String> {
    // The inner block's `flag` is the imported constant, so the call passes
    // `false` although the function's own `let` says `true`.
    let class = predicate_class_beside(
        IF_OWNER,
        "flag || price > 100",
        "flag || price >= 100",
        "assert_eq!(app::cut(100, true), 1);",
        &[(
            "tests/u.rs",
            "#![allow(non_upper_case_globals)]\nmod m {\n    pub const flag: bool = false;\n}\n#[test]\nfn u() {\n    let flag = true;\n    let got = {\n        use crate::m::*;\n        app::cut(100, flag)\n    };\n    assert_eq!(got, 1);\n}\n",
        )],
    )?;
    if class != "exposed" {
        return Err(format!("expected exposed, found {class}"));
    }
    Ok(())
}

#[test]
fn a_parameter_shadowed_under_another_spelling_keeps_the_verdict() -> Result<(), String> {
    // The owner's `let` makes the guard false for every call, so the call on
    // the boundary tells the versions apart. Without it the guard decides.
    let row = |owner| {
        (
            owner,
            "\u{e9} || price > 100",
            "\u{e9} || price >= 100",
            "assert_eq!(app::cut(100, true), 1);",
        )
    };
    expect_class(&[row(RESPELLED_SHADOW_OWNER)], "exposed")?;
    expect_class(&[row(BRACE_COMMENT_SHADOW_OWNER)], "exposed")?;
    expect_class(&[row(ACCENTED_COMMENT_OWNER)], "infection_unknown")
}

#[test]
fn a_changed_guard_no_call_tells_apart_is_not_exposed() -> Result<(), String> {
    // The edit moves the guard and the comparison together, and the one
    // call gets the same result from the whole condition before and after.
    expect_class(
        &[
            (
                IF_OWNER,
                "!flag && price > 100",
                "flag && price >= 100",
                "assert_eq!(app::cut(100, false), 2);",
            ),
            (
                IF_OWNER,
                "!flag && price > 100",
                "flag && price >= 100",
                "let flag = false;\n    assert_eq!(app::cut(100, flag), 2);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "!flag || price >= 100",
                "assert_eq!(app::cut(100, true), 1);",
            ),
            (
                IF_OWNER,
                "!flag || price > 100",
                "flag || price >= 100",
                "assert_eq!(app::cut(100, false), 1);",
            ),
        ],
        "infection_unknown",
    )
}

#[test]
fn a_changed_guard_some_call_tells_apart_stays_exposed() -> Result<(), String> {
    // The whole condition differs between the versions for some call, or the
    // call's guard is not read.
    expect_class(
        &[
            (
                IF_OWNER,
                "!flag && price > 100",
                "flag && price >= 100",
                "assert_eq!(app::cut(100, true), 1);",
            ),
            (
                IF_OWNER,
                "!flag && price > 100",
                "flag && price >= 100",
                "assert_eq!(app::cut(100, false), 2);\n    assert_eq!(app::cut(100, true), 1);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "!flag || price >= 100",
                "assert_eq!(app::cut(100, false), 1);",
            ),
            (
                IF_OWNER,
                "!flag && price > 100",
                "flag && price >= 100",
                "assert_eq!(app::cut(100, false), 2);\n    assert_eq!(app::cut(100, 2 > 1), 1);",
            ),
            // Here the constant or the import below the `if` is the
            // condition's `flag`.
            (
                CONST_BELOW_OWNER,
                "!flag && price > 100",
                "flag && price >= 100",
                "assert_eq!(app::cut(100, false), 2);",
            ),
            (
                IMPORT_BELOW_OWNER,
                "!flag && price > 100",
                "flag && price >= 100",
                "assert_eq!(app::cut(100, false), 2);",
            ),
        ],
        "exposed",
    )
}

#[test]
fn a_changed_guard_beside_another_edit_keeps_its_verdict() -> Result<(), String> {
    // The diff also replaces `let flag = !flag;`, so the old result for this
    // call was 1. The changed line alone would say 2 on both versions; it is read
    // only as the owner's sole change.
    let after = "pub fn cut(price: u32, flag: bool) -> u32 {\n    let _seen = 0;\n    if flag && price > 100 {\n        1\n    } else {\n        2\n    }\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,2 +2,2 @@\n-    let flag = !flag;\n-    if !flag && price >= 100 {\n+    let _seen = 0;\n+    if flag && price > 100 {\n";
    let class = predicate_of(classes_of(
        after,
        diff,
        "assert_eq!(app::cut(100, true), 2);",
        &[],
    )?)?;
    if class != "exposed" {
        return Err(format!("expected exposed, found {class}"));
    }
    Ok(())
}

#[test]
fn a_disjunction_the_rule_cannot_place_keeps_its_verdict() -> Result<(), String> {
    // Each of these tells the versions apart, and each is outside the rule:
    // an operand that is not a plain parameter, a guard or a compared
    // argument that is not a literal, an earlier branch, a second call that
    // does decide (spelled plainly, with
    // a negated literal, or with a nested call), and a call the reading
    // cannot see through a function value. They read as they did
    // before the `||` rule.
    expect_class(
        &[
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "assert_eq!(app::cut(100, true), 1);\n    assert_eq!(app::cut(99 + 1, false), 1);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "assert_eq!(app::cut(100, true), 1);\n    assert_eq!(app::cut(100, false), 1);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "assert_eq!(app::cut(100, true), 1);\n    assert_eq!(app::cut(100, !true), 1);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "assert_eq!(app::cut(100, true), 1);\n    assert_eq!(app::cut(u32::min(100, 200), false), 1);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "assert_eq!(app::cut(100, true), 1);\n    let cut: fn(u32, bool) -> u32 = app::cut;\n    assert_eq!(cut(100, false), 1);",
            ),
            (
                HELPER_OWNER,
                "even(price + 1) || price > 100",
                "even(price + 1) || price >= 100",
                "assert_eq!(app::cut(100, true), 1);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "assert_eq!(app::cut(100, 1 > 2), 1);",
            ),
            (
                ELSE_IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "assert_eq!(app::cut(100, false), 1);",
            ),
            (
                IF_OWNER,
                "!flag || price > 100",
                "flag || price >= 100",
                "assert_eq!(app::cut(100, true), 1);",
            ),
        ],
        "exposed",
    )
}

#[test]
fn a_suite_without_the_boundary_value_keeps_its_missing_boundary() -> Result<(), String> {
    // No test passes 100, so the missing boundary test is the right advice,
    // also when a comment, a string or production code spells such a call.
    expect_class(
        &[
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "assert_eq!(app::cut(99, false), 2);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "// cut(100, true)\n    assert_eq!(app::cut(99, false), 2);",
            ),
            (
                IF_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "let _call = \"cut(100, true)\";\n    assert_eq!(app::cut(99, false), 2);",
            ),
            (
                IF_OWNER,
                "!flag && price > 100",
                "flag && price >= 100",
                "assert_eq!(app::cut(99, false), 2);",
            ),
            (
                PRODUCTION_CALL_OWNER,
                "flag || price > 100",
                "flag || price >= 100",
                "assert_eq!(app::cut(99, false), 2);",
            ),
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_deciding_call_the_scan_cannot_read_keeps_the_verdict() -> Result<(), String> {
    // `tests/t.rs` holds only the call another operand decides. The call
    // that tells the versions apart sits where the text scan cannot read it,
    // so the rule must stay out of the way.
    const DECIDES: &str = "#[test]\nfn u() {\n    assert_eq!(app::cut(100, false), 1);\n}\n";
    let cases: [(&str, &[(&str, &str)]); 5] = [
        (
            "an included file",
            &[
                ("tests/u.rs", "include!(\"u.inc\");\n"),
                ("tests/u.inc", DECIDES),
            ],
        ),
        (
            "a path attribute",
            &[
                ("tests/u.rs", "#[path = \"fixtures/u.rs\"]\nmod t;\n"),
                ("tests/fixtures/u.rs", DECIDES),
            ],
        ),
        (
            "a module in a directory the walk skips",
            &[
                ("tests/u.rs", "mod fixtures;\n"),
                ("tests/fixtures/mod.rs", DECIDES),
            ],
        ),
        (
            "a macro that rewrites the arguments",
            &[(
                "tests/u.rs",
                "macro_rules! off {\n    ($($f:ident)::+ ($p:expr, $g:expr)) => {\n        $($f)::+($p, !$g)\n    };\n}\n#[test]\nfn u() {\n    assert_eq!(off!(app::cut(100, true)), 1);\n}\n",
            )],
        ),
        (
            "a literal that wraps to the boundary",
            &[(
                "tests/u.rs",
                "#![allow(overflowing_literals)]\n#[test]\nfn u() {\n    assert_eq!(app::cut(4294967396, false), 1);\n}\n",
            )],
        ),
    ];
    let mut wrong = Vec::new();
    for (name, beside) in cases {
        let class = predicate_class_beside(
            IF_OWNER,
            "flag || price > 100",
            "flag || price >= 100",
            "assert_eq!(app::cut(100, true), 1);",
            beside,
        )?;
        if class != "exposed" {
            wrong.push(format!("{name}: {class}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("; "))
    }
}

const LETTER_AND_COUNT: &str = "pub fn f(c: char, n: u32) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";
const TWO_LETTERS: &str = "pub fn f(c: char, d: char) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";
const TWO_COUNTS: &str = "pub fn f(m: u32, n: u32) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";
const COUNT: &str =
    "pub fn f(n: u32) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";

/// #21176: an input equal to a literal of the condition both versions share
/// says nothing about the condition that changed.
#[test]
fn an_input_at_the_boundary_of_an_unchanged_operand_is_not_exposed() -> Result<(), String> {
    expect_class(
        &[
            (
                LETTER_AND_COUNT,
                "c == 'a' && n >= 5",
                "c == 'a' && n > 5",
                "assert_eq!(app::f('a', 9), 1);",
            ),
            (
                TWO_LETTERS,
                "c == 'a' && d == 'c'",
                "c == 'a' && d == 'b'",
                "assert_eq!(app::f('a', 'z'), 2);",
            ),
            (
                COUNT,
                "n > 4 && n <= 10",
                "n > 4 && n < 10",
                "for input in [4] {\n        assert_eq!(app::f(input), 2);\n    }",
            ),
            // The limit moved, and the versions agree at 5 and at 9.
            (
                LETTER_AND_COUNT,
                "c == 'a' && n > 5",
                "c == 'a' && n > 7",
                "assert_eq!(app::f('a', 5), 2);\n    assert_eq!(app::f('a', 9), 1);",
            ),
            // A value between the limits, passed as another argument.
            (
                TWO_COUNTS,
                "m > 0 && n > 5",
                "m > 0 && n > 7",
                "assert_eq!(app::f(6, 9), 1);",
            ),
        ],
        "weakly_exposed",
    )
}

/// The other half of #21176: an input at the changed condition's own boundary
/// keeps the credit, and so does the value an equality used to name.
#[test]
fn an_input_at_the_changed_operand_boundary_stays_exposed() -> Result<(), String> {
    expect_class(
        &[
            (
                LETTER_AND_COUNT,
                "c == 'a' && n >= 5",
                "c == 'a' && n > 5",
                "assert_eq!(app::f('a', 5), 2);",
            ),
            (
                TWO_LETTERS,
                "c == 'a' && d == 'c'",
                "c == 'a' && d == 'b'",
                "assert_eq!(app::f('a', 'c'), 2);",
            ),
            (
                COUNT,
                "n > 4 && n <= 10",
                "n > 4 && n < 10",
                "for input in [10] {\n        assert_eq!(app::f(input), 2);\n    }",
            ),
            // The limit moved: the versions differ between the two limits.
            (
                LETTER_AND_COUNT,
                "c == 'a' && n > 5",
                "c == 'a' && n > 7",
                "assert_eq!(app::f('a', 6), 2);",
            ),
            (
                LETTER_AND_COUNT,
                "c == 'a' && n > 1_000",
                "c == 'a' && n > 2_000",
                "assert_eq!(app::f('a', 1_500), 2);",
            ),
        ],
        "exposed",
    )
}

const TWO_FIELDS: &str = "pub struct Point {\n    pub a: i32,\n    pub b: i32,\n}\n\npub fn f(p: &Point) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";
const TEXT: &str =
    "pub fn f(s: &str) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";

/// #21230: an input at the boundary of the operand that the condition now
/// reads says nothing about the operand it read before.
#[test]
fn an_input_at_which_the_swapped_operand_agrees_is_not_exposed() -> Result<(), String> {
    expect_class(
        &[
            (
                TWO_FIELDS,
                "p.b > 5",
                "p.a > 5",
                "assert_eq!(app::f(&app::Point { a: 5, b: 5 }), 2);",
            ),
            (
                TWO_FIELDS,
                "p.b > 5",
                "p.a > 5",
                "assert_eq!(app::f(&app::Point { a: 5, b: 0 }), 2);",
            ),
            (
                TEXT,
                "s.trim().len() > 3",
                "s.len() > 3",
                "assert_eq!(app::f(\"abc\"), 2);",
            ),
            // The value is not the same throughout the test, or not read.
            (
                TWO_FIELDS,
                "p.b > 5",
                "p.a > 5",
                "let hi = 9;\n    let hi = hi - 5;\n    assert_eq!(app::f(&app::Point { a: 5, b: hi }), 2);",
            ),
            (
                TWO_FIELDS,
                "p.b > 5",
                "p.a > 5",
                "let mut hi = 9;\n    hi -= 5;\n    assert_eq!(app::f(&app::Point { a: 5, b: hi }), 2);",
            ),
        ],
        "infection_unknown",
    )
}

/// The other half of #21230: an input at which the two operands give
/// different answers keeps the credit, and so does an edit of the limit.
#[test]
fn an_input_that_separates_the_swapped_operand_stays_exposed() -> Result<(), String> {
    expect_class(
        &[
            (
                TWO_FIELDS,
                "p.b > 5",
                "p.a > 5",
                "assert_eq!(app::f(&app::Point { a: 5, b: 9 }), 2);",
            ),
            (
                TWO_FIELDS,
                "p.a > 4",
                "p.a > 5",
                "assert_eq!(app::f(&app::Point { a: 5, b: 5 }), 2);",
            ),
            (
                TEXT,
                "s.trim().len() >= 3",
                "s.len() >= 3",
                "assert_eq!(app::f(\" ab\"), 1);",
            ),
            // The values are held in locals.
            (
                TWO_FIELDS,
                "p.b > 5",
                "p.a > 5",
                "let hi = 9;\n    assert_eq!(app::f(&app::Point { a: 5, b: hi }), 2);",
            ),
            (
                TWO_FIELDS,
                "p.b > 5",
                "p.a > 5",
                "let a = 5;\n    let b = 9;\n    assert_eq!(app::f(&app::Point { a, b }), 2);",
            ),
        ],
        "exposed",
    )
}

const KIND_AND_COUNT: &str = "#[derive(Debug, Clone, Copy, PartialEq)]\npub enum Kind {\n    Open,\n    Paid,\n}\n\npub fn f(kind: Kind, n: u32) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";
const FIELD_AND_LIMIT: &str = "pub struct Point {\n    pub on: bool,\n    pub n: i32,\n}\n\npub fn f(p: &Point, limit: i32) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";
const FLAG_AND_COUNT: &str = "pub fn f(on: bool, n: u32) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";
const TEXT_AND_COUNT: &str = "pub fn f(s: &str, n: u32) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";
const OPTION_AND_COUNT: &str = "pub fn f(o: Option<u8>, n: u32) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";
const TWO_FLOATS: &str = "pub fn f(a: f64, n: f64) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";

/// #21394: a part of the condition that reads a variant, a field, a `bool`, a
/// length or an `Option` decides with the changed part which call separates
/// the versions.
#[test]
fn a_boundary_call_beside_a_part_that_is_no_integer_is_exposed() -> Result<(), String> {
    expect_class(
        &[
            (
                KIND_AND_COUNT,
                "kind == Kind::Paid && n >= 50",
                "kind == Kind::Paid && n > 50",
                "assert_eq!(app::f(app::Kind::Paid, 50), 2);",
            ),
            (
                KIND_AND_COUNT,
                "kind != Kind::Paid && n >= 50",
                "kind != Kind::Paid && n > 50",
                "assert_eq!(app::f(app::Kind::Open, 50), 2);",
            ),
            (
                TWO_FIELDS,
                "p.a > 0 && p.b >= 50",
                "p.a > 0 && p.b > 50",
                "assert_eq!(app::f(&app::Point { a: 1, b: 50 }), 2);",
            ),
            (
                FIELD_AND_LIMIT,
                "p.on && p.n >= limit",
                "p.on && p.n > limit",
                "assert_eq!(app::f(&app::Point { on: true, n: 50 }, 50), 2);",
            ),
            (
                FIELD_AND_LIMIT,
                "p.n >= limit",
                "p.n > limit",
                "assert_eq!(app::f(&app::Point { on: false, n: 50 }, 50), 2);",
            ),
            (
                FLAG_AND_COUNT,
                "on && n >= 50",
                "on && n > 50",
                "assert_eq!(app::f(true, 50), 2);",
            ),
            (
                TEXT_AND_COUNT,
                "n > 0 && s.len() >= 3",
                "n > 0 && s.len() > 3",
                "assert_eq!(app::f(\"abc\", 1), 2);",
            ),
            (
                TEXT_AND_COUNT,
                "!s.is_empty() && n >= 50",
                "!s.is_empty() && n > 50",
                "assert_eq!(app::f(\"abc\", 50), 2);",
            ),
            (
                OPTION_AND_COUNT,
                "o.is_some() && n >= 50",
                "o.is_some() && n > 50",
                "assert_eq!(app::f(Some(1), 50), 2);",
            ),
            (
                TWO_FLOATS,
                "a > 0.0 && n >= 12.5",
                "a > 0.0 && n > 12.5",
                "assert_eq!(app::f(0.5, 12.5), 2);",
            ),
        ],
        "exposed",
    )
}

/// The other half of #21394: the same boundary value beside a part that
/// already decides the condition is the same on both versions.
#[test]
fn a_boundary_value_that_the_other_part_shuts_out_is_not_exposed() -> Result<(), String> {
    for (owner, old, new, body) in [
        (
            KIND_AND_COUNT,
            "kind == Kind::Paid && n >= 50",
            "kind == Kind::Paid && n > 50",
            "assert_eq!(app::f(app::Kind::Open, 50), 2);",
        ),
        (
            TWO_FIELDS,
            "p.a > 0 && p.b >= 50",
            "p.a > 0 && p.b > 50",
            "assert_eq!(app::f(&app::Point { a: 0, b: 50 }), 2);",
        ),
        (
            FIELD_AND_LIMIT,
            "p.on && p.n >= limit",
            "p.on && p.n > limit",
            "assert_eq!(app::f(&app::Point { on: false, n: 50 }, 50), 2);",
        ),
        (
            FIELD_AND_LIMIT,
            "p.n >= limit",
            "p.n > limit",
            "assert_eq!(app::f(&app::Point { on: true, n: 49 }, 50), 2);",
        ),
        (
            FLAG_AND_COUNT,
            "on && n >= 50",
            "on && n > 50",
            "assert_eq!(app::f(false, 50), 2);",
        ),
        (
            TEXT_AND_COUNT,
            "n > 0 && s.len() >= 3",
            "n > 0 && s.len() > 3",
            "assert_eq!(app::f(\"abc\", 0), 2);",
        ),
        (
            OPTION_AND_COUNT,
            "o.is_some() && n >= 50",
            "o.is_some() && n > 50",
            "assert_eq!(app::f(None, 50), 2);",
        ),
        (
            TWO_FLOATS,
            "a > 0.0 && n >= 12.5",
            "a > 0.0 && n > 12.5",
            "assert_eq!(app::f(0.0, 12.5), 2);",
        ),
    ] {
        let class = predicate_class(owner, old, new, body)?;
        assert_ne!(class, "exposed", "{old} -> {new}: {body}");
    }
    Ok(())
}

/// #21394: `f(0, 9)` takes the other branch when `m == 0` is added, and
/// returns zero from both.
#[test]
fn a_call_with_one_result_on_both_versions_is_not_exposed() -> Result<(), String> {
    const PRODUCT: &str = "pub fn f(m: u32, n: u32) -> u32 {\n    if COND {\n        return 0;\n    }\n    m * n\n}\n";
    let (old, new) = ("n > 50 && m > 9", "n > 50 || m > 9");
    let class = predicate_class(PRODUCT, old, new, "assert_eq!(app::f(0, 90), 0);")?;
    assert_ne!(class, "exposed");
    // The same edit at an input whose result it changes.
    let class = predicate_class(PRODUCT, old, new, "assert_eq!(app::f(1, 90), 0);")?;
    assert_eq!(class, "exposed");
    Ok(())
}

/// #21394: the rest of the owner is not evaluated, but the old branch returns
/// one literal. A test that expects that literal passes on the old code too.
#[test]
fn a_call_that_expects_the_literal_of_the_old_branch_is_not_exposed() -> Result<(), String> {
    const NUMBER: &str = "pub fn f(s: &str) -> Option<u32> {\n    if COND {\n        return None;\n    }\n    s.parse().ok()\n}\n";
    const TABLE: &str = "for (given, want) in [(\"abc\", None), (\"\", None)] {\n        assert_eq!(app::f(given), want);\n    }";
    let (old, new) = ("s.len() >= 3", "s.len() > 3");
    for (body, exposed) in [
        ("assert_eq!(app::f(\"123\"), Some(123));", true),
        ("assert_eq!(app::f(\"abc\"), None);", false),
        ("assert_eq!(None, app::f(\"abc\"));", false),
        (TABLE, false),
    ] {
        let class = predicate_class(NUMBER, old, new, body)?;
        assert_eq!(class == "exposed", exposed, "{body}: {class}");
    }
    Ok(())
}

/// #21394: a `PartialEq` written by hand may join variants, so the comparison
/// with a variant is not read.
#[test]
fn an_enum_compared_by_hand_written_code_is_not_read() -> Result<(), String> {
    let owner = KIND_AND_COUNT.replace("Copy, PartialEq)", "Copy)").replace(
        "pub fn f(",
        "impl PartialEq for Kind {\n    fn eq(&self, _: &Self) -> bool {\n        false\n    }\n}\n\npub fn f(",
    );
    let class = predicate_class(
        &owner,
        "kind == Kind::Paid && n >= 50",
        "kind == Kind::Paid && n > 50",
        "assert_eq!(app::f(app::Kind::Paid, 50), 2);",
    )?;
    assert_ne!(class, "exposed");
    Ok(())
}

/// #21394: a branch that computes its value is evaluated for the call. A clamp
/// returns 50 for `f(Paid, 50)` on both versions; `n - 50` does not.
#[test]
fn a_call_whose_branches_compute_their_value_is_read_by_that_value() -> Result<(), String> {
    const COMPUTED: &str = "#[derive(Debug, Clone, Copy, PartialEq)]\npub enum Kind {\n    Open,\n    Paid,\n}\n\nfn fee(n: u32) -> u32 {\n    n / 10\n}\n\npub fn f(kind: Kind, n: u32) -> u32 {\n    if COND {\n        TAKEN\n    } else {\n        PASSED\n    }\n}\n";
    let (old, new) = (
        "kind == Kind::Paid && n > 50",
        "kind == Kind::Paid && n >= 50",
    );
    for (taken, passed, expected, exposed) in [
        ("50", "n", "50", false),
        ("n - 50", "0", "0", false),
        ("n - 50", "n", "0", true),
        ("n * 2", "n", "100", true),
        // The value of the old branch is not read.
        ("5", "fee(n)", "5", false),
    ] {
        let owner = COMPUTED.replace("TAKEN", taken).replace("PASSED", passed);
        for check in [
            format!("assert_eq!(app::f(app::Kind::Paid, 50), {expected});"),
            format!("assert!(app::f(app::Kind::Paid, 50) == {expected});"),
        ] {
            let class = predicate_class(&owner, old, new, &check)?;
            assert_eq!(class == "exposed", exposed, "{taken}/{passed}: {class}");
        }
    }
    Ok(())
}

/// #21394: a check that hides the changed result shows nothing: a mask over
/// it, or a guard in a closure whose `Err` the test drops. The plain spellings
/// of the same check notice the edit.
#[test]
fn only_a_check_of_the_result_itself_separates_the_versions() -> Result<(), String> {
    let (old, new) = (
        "kind == Kind::Paid && n > 50",
        "kind == Kind::Paid && n >= 50",
    );
    for (body, exposed) in [
        ("assert_eq!(app::f(app::Kind::Paid, 50), 1);", true),
        ("assert!(app::f(app::Kind::Paid, 50) == 1);", true),
        (
            "let got = app::f(app::Kind::Paid, 50);\n    assert_eq!(got, 1);",
            true,
        ),
        ("assert_eq!(app::f(app::Kind::Paid, 50).min(1), 1);", false),
        (
            "let check = || -> Result<(), String> {\n        if app::f(app::Kind::Paid, 50) != 1 {\n            return Err(String::new());\n        }\n        Ok(())\n    };\n    let _ = check();",
            false,
        ),
    ] {
        let class = predicate_class(KIND_AND_COUNT, old, new, body)?;
        assert_eq!(class == "exposed", exposed, "{body}: {class}");
    }
    Ok(())
}

/// #21394: `Z.f(Paid, 50)` calls the method of another type, which never
/// changed. The one call of the changed method passes `Free`.
#[test]
fn a_method_of_another_type_does_not_separate_the_versions() -> Result<(), String> {
    const TWO_TYPES: &str = "#[derive(Clone, Copy, PartialEq)]\npub enum Kind {\n    Free,\n    Paid,\n}\npub struct A;\npub struct Z;\nimpl Z {\n    pub fn f(&self, _kind: Kind, _n: u32) -> u32 {\n        2\n    }\n}\nimpl A {\n    pub fn f(&self, kind: Kind, n: u32) -> u32 {\n        if COND {\n            1\n        } else {\n            2\n        }\n    }\n}\n";
    let class = predicate_class(
        TWO_TYPES,
        "kind == Kind::Paid && n >= 50",
        "kind == Kind::Paid && n > 50",
        "assert_eq!(app::Z.f(app::Kind::Paid, 50), 2);\n    assert_eq!(app::A.f(app::Kind::Free, 40), 2);",
    )?;
    assert_ne!(class, "exposed");
    Ok(())
}

/// #21394: a check of one part of a returned tuple, list, `Option` or string
/// notices the edit when that part differs, and only then. The part is
/// evaluated on both versions.
#[test]
fn a_check_of_one_returned_part_is_read_by_that_part() -> Result<(), String> {
    const PARTS: &str = "pub fn f(a: i32, n: i32) -> RETURNED {\n    if COND {\n        TAKEN\n    } else {\n        PASSED\n    }\n}\n";
    let (old, new) = ("a > 0 && n >= 50", "a > 0 && n > 50");
    let tuple = ("(i32, i32)", "(4, 1)", "(4, 2)");
    let list = ("Vec<i32>", "vec![4, 1]", "vec![4, 2]");
    let option = ("Option<i32>", "Some(1)", "None");
    let text = ("String", "\"abc\".to_string()", "\"abd\".to_string()");
    for ((returned, taken, passed), body, exposed) in [
        (tuple, "assert_eq!(app::f(1, 50), (4, 2));", true),
        (tuple, "assert_eq!(f(1, 50), (4, 2));", true),
        (tuple, "assert_eq!(f(1, 50).1, 2);", true),
        (tuple, "assert_eq!(f(1, 50).0, 4);", false),
        (tuple, "assert_eq!(f(0, 50).1, 2);", false),
        (
            tuple,
            "let got = f(1, 50);\n    assert_eq!(got, (4, 2));",
            true,
        ),
        (list, "assert_eq!(f(1, 50)[1], 2);", true),
        (list, "assert_eq!(f(1, 50).len(), 2);", false),
        (option, "assert_eq!(f(1, 50).is_none(), true);", true),
        (option, "assert_eq!(f(1, 50).unwrap_or(7), 7);", true),
        (option, "assert_eq!(f(1, 50).unwrap_or(1), 1);", false),
        (text, "assert_eq!(f(1, 50), \"abd\");", true),
        (text, "assert_eq!(f(1, 50).len(), 3);", false),
        // Both versions give another value than 7.
        (tuple, "assert_ne!(f(1, 50).1, 7);", false),
    ] {
        let owner = PARTS
            .replace("RETURNED", returned)
            .replace("TAKEN", taken)
            .replace("PASSED", passed);
        let body = if body.contains("app::") {
            body.to_string()
        } else {
            format!("use app::f;\n    {body}")
        };
        let class = predicate_class(&owner, old, new, &body)?;
        assert_eq!(class == "exposed", exposed, "{body}: {class}");
    }
    Ok(())
}

/// #21446: a condition over the elements of a list is judged at each element
/// that the call spells.
#[test]
fn a_boundary_element_is_credited_and_another_is_not() -> Result<(), String> {
    const ITEM: &str =
        "#[derive(Clone, Debug, PartialEq)]\npub struct Item {\n    pub n: i32,\n}\n\n";
    let count = "pub fn f(v: &[i32]) -> u32 {\n    let mut n = 0;\n    for x in v {\n        if COND {\n            n += 1;\n        }\n    }\n    n\n}\n";
    let collect = "pub fn f(least: i32, v: Vec<i32>) -> Vec<i32> {\n    let mut out = Vec::new();\n    for &x in &v {\n        if COND {\n            out.push(x);\n        }\n    }\n    out\n}\n";
    let search = "pub fn f(v: &[i32]) -> bool {\n    for x in v.iter() {\n        if COND {\n            return true;\n        }\n    }\n    false\n}\n";
    let fields = format!(
        "{ITEM}pub fn f(v: &[Item]) -> usize {{\n    v.iter().filter(|item| COND).count()\n}}\n"
    );
    for (owner, old, new, body, exposed) in [
        (
            count,
            "*x >= 5",
            "*x > 5",
            "assert_eq!(app::f(&[5, 6]), 1);",
            true,
        ),
        (
            count,
            "*x >= 5",
            "*x > 5",
            "assert_eq!(app::f(&[4, 6]), 1);",
            false,
        ),
        (
            count,
            "*x >= 5",
            "*x > 5",
            "assert_eq!(app::f(&[]), 0);",
            false,
        ),
        (
            collect,
            "x >= least",
            "x > least",
            "assert_eq!(app::f(5, vec![5, 6]), vec![6]);",
            true,
        ),
        (
            collect,
            "x >= least",
            "x > least",
            "assert_eq!(app::f(4, vec![5, 6]), vec![5, 6]);",
            false,
        ),
        (
            search,
            "*x >= 5",
            "*x > 5",
            "assert_eq!(app::f(&[5]), false);",
            true,
        ),
        // Another element is found on both versions.
        (
            search,
            "*x >= 5",
            "*x > 5",
            "assert_eq!(app::f(&[5, 6]), true);",
            false,
        ),
        (
            fields.as_str(),
            "item.n >= 5",
            "item.n > 5",
            "assert_eq!(app::f(&[app::Item { n: 5 }, app::Item { n: 6 }]), 1);",
            true,
        ),
        (
            fields.as_str(),
            "item.n >= 5",
            "item.n > 5",
            "assert_eq!(app::f(&[app::Item { n: 4 }, app::Item { n: 6 }]), 1);",
            false,
        ),
    ] {
        let class = predicate_class(owner, old, new, body)?;
        assert_eq!(class == "exposed", exposed, "{new}, {body}: {class}");
    }
    Ok(())
}

/// #21446: `f(5, vec![6, 5])` is `[6]` with `>` and `[6, 5]` with `>=`. Only a
/// test that compares the whole list or its length tells them apart.
#[test]
fn a_read_of_a_part_of_the_list_is_not_credited() -> Result<(), String> {
    let collect = "pub fn f(least: i32, v: Vec<i32>) -> Vec<i32> {\n    let mut out = Vec::new();\n    for &x in &v {\n        if COND {\n            out.push(x);\n        }\n    }\n    out\n}\n";
    for (owner, body, exposed) in [
        (collect, "assert_eq!(app::f(5, vec![6, 5]), vec![6]);", true),
        (collect, "assert_eq!(app::f(5, vec![6, 5]).len(), 1);", true),
        (
            collect,
            "let r = app::f(5, vec![6, 5]);\n    assert_eq!(r, vec![6]);",
            true,
        ),
        (
            collect,
            "let r = app::f(5, vec![6, 5]);\n    assert_eq!(r.len(), 1);",
            true,
        ),
        (collect, "assert_eq!(app::f(5, vec![6, 5])[0], 6);", false),
        (
            collect,
            "assert_eq!(app::f(5, vec![6, 5]).first(), Some(&6));",
            false,
        ),
        (
            collect,
            "assert_eq!(app::f(5, vec![6, 5]).is_empty(), false);",
            false,
        ),
        (
            collect,
            "assert_eq!(app::f(0, vec![0, 6]).iter().sum::<i32>(), 6);",
            false,
        ),
        (
            collect,
            "let r = app::f(5, vec![6, 5]);\n    assert_eq!(r[0], 6);",
            false,
        ),
        (
            collect,
            "let r = app::f(5, vec![6, 5]);\n    assert_eq!(r.len().min(1), 1);",
            false,
        ),
        (
            collect,
            "let mut r = app::f(5, vec![6, 5]);\n    r.truncate(1);\n    assert_eq!(r, vec![6]);",
            false,
        ),
        // Both sides are the result, or the check reads a part of it through
        // another binding of the name.
        (
            collect,
            "let r = app::f(5, vec![6, 5]);\n    let want = r.clone();\n    assert_eq!(r, want);",
            false,
        ),
        (
            collect,
            "let r = app::f(5, vec![6, 5]);\n    let n = r.len();\n    assert_eq!(r.len(), n);",
            false,
        ),
        (
            collect,
            "let r = app::f(5, vec![6, 5]);\n    let check = |r: &[i32]| assert_eq!(r, [6]);\n    check(&r[..1]);",
            false,
        ),
        // The whole list of another call.
        (
            collect,
            "assert_eq!(app::f(5, vec![6, 5])[0], 6);\n    assert_eq!(app::f(4, vec![6, 5]), vec![6, 5]);",
            false,
        ),
    ] {
        let class = predicate_class(owner, "x >= least", "x > least", body)?;
        assert_eq!(class == "exposed", exposed, "{body}: {class}");
    }
    Ok(())
}

/// #21446: `position` differs in value, not in being found, so only a read of
/// the whole `Option` tells the two versions apart.
#[test]
fn a_position_differs_only_where_the_whole_option_is_read() -> Result<(), String> {
    let owner = "pub fn f(v: &[i32]) -> Option<usize> {\n    v.iter().position(|x| COND)\n}\n";
    for (body, class) in [
        ("assert_eq!(app::f(&[5, 6]), Some(1));", "exposed"),
        ("assert_eq!(app::f(&[5, 6]).unwrap(), 1);", "exposed"),
        (
            "assert_eq!(app::f(&[5, 6]).is_some(), true);",
            "infection_unknown",
        ),
    ] {
        assert_eq!(
            predicate_class(owner, "*x >= 5", "*x > 5", body)?,
            class,
            "{body}"
        );
    }
    Ok(())
}

/// #21446: a comparison of a computed value is evaluated at the call too.
#[test]
fn a_comparison_of_a_computed_value_is_judged_at_the_call() -> Result<(), String> {
    let owner = "pub fn f(a: i32, n: i32) -> i32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";
    for (old, new, body, exposed) in [
        (
            "n % 50 != a",
            "n % 50 == a",
            "assert_eq!(app::f(1, 51), 1);",
            true,
        ),
        (
            "n % 50 == a",
            "n % 10 == a",
            "assert_eq!(app::f(1, 11), 1);",
            true,
        ),
        // Both versions give the same remainder.
        (
            "n % 50 == a",
            "n % 10 == a",
            "assert_eq!(app::f(1, 51), 1);",
            false,
        ),
    ] {
        let class = predicate_class(owner, old, new, body)?;
        assert_eq!(class == "exposed", exposed, "{new}, {body}: {class}");
    }
    Ok(())
}

/// #21440: a question about a string is answered for the string that the call
/// spells.
#[test]
fn a_string_that_separates_the_versions_is_credited() -> Result<(), String> {
    let owner =
        "pub fn f(s: &str) -> i32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";
    for (old, new, body, exposed) in [
        (
            "s.starts_with(\"test_\")",
            "s.starts_with(\"test\")",
            "assert_eq!(app::f(\"tests\"), 1);",
            true,
        ),
        (
            "s.starts_with(\"test_\")",
            "s.starts_with(\"test\")",
            "assert_eq!(app::f(\"test_x\"), 1);",
            false,
        ),
        (
            "s.ends_with('/') && s.is_empty()",
            "s.ends_with('/') || s.is_empty()",
            "assert_eq!(app::f(\"\"), 1);",
            true,
        ),
        (
            "s.ends_with('/') && s.is_empty()",
            "s.ends_with('/') || s.is_empty()",
            "assert_eq!(app::f(\"a\"), 2);",
            false,
        ),
        (
            "s.contains(\"a\") && s != \"ab\"",
            "s.contains(\"a\") && s != \"abc\"",
            "assert_eq!(app::f(\"ab\"), 1);",
            true,
        ),
        (
            "s.contains(\"a\") && s != \"ab\"",
            "s.contains(\"a\") && s != \"abc\"",
            "assert_eq!(app::f(\"ac\"), 1);",
            false,
        ),
    ] {
        let class = predicate_class(owner, old, new, body)?;
        assert_eq!(class == "exposed", exposed, "{new}, {body}: {class}");
    }
    Ok(())
}

/// #21440: a condition that the function returns is judged as one in an `if`.
#[test]
fn a_returned_condition_is_judged_at_the_call() -> Result<(), String> {
    for (owner, old, new, body, exposed) in [
        (
            "pub fn f(v: &[i32]) -> bool {\n    COND\n}\n",
            "v.len() > 3",
            "v.len() >= 3",
            "assert!(app::f(&[1, 2, 3]));",
            true,
        ),
        (
            "pub fn f(v: &[i32]) -> bool {\n    COND\n}\n",
            "v.len() > 3",
            "v.len() >= 3",
            "assert!(app::f(&[1, 2, 3, 4]));",
            false,
        ),
        (
            "pub fn f(v: &[i32]) -> bool {\n    COND\n}\n",
            "v.len() > 3",
            "v.len() < 3",
            "assert!(!app::f(&[1, 2, 3, 4]));",
            true,
        ),
        (
            "pub fn f(v: &[i32]) -> bool {\n    COND\n}\n",
            "v.len() > 3",
            "v.len() >= 3",
            "assert!(app::f(&[1, 2, 3]) || app::f(&[]) || true);",
            false,
        ),
        (
            "pub fn f(v: &[i32]) -> Vec<i32> {\n    v.iter().copied().filter(|&x| COND).collect()\n}\n",
            "x >= 10",
            "x > 10",
            "assert_eq!(app::f(&[10, 20]), vec![20]);",
            true,
        ),
        (
            "pub fn f(v: &[i32]) -> Vec<i32> {\n    v.iter().copied().filter(|&x| COND).collect()\n}\n",
            "x >= 10",
            "x > 10",
            "assert_eq!(app::f(&[5, 20]), vec![20]);",
            false,
        ),
        // Two lists that differ may share the part that the test reads.
        (
            "pub fn f(v: &[i32]) -> Vec<i32> {\n    v.iter().filter(|x| COND).copied().collect()\n}\n",
            "**x > 5",
            "**x >= 5",
            "assert_eq!(app::f(&[6, 5]), [6, 5]);",
            true,
        ),
        (
            "pub fn f(v: &[i32]) -> Vec<i32> {\n    v.iter().filter(|x| COND).copied().collect()\n}\n",
            "**x > 5",
            "**x >= 5",
            "assert_eq!(app::f(&[6, 5]).len(), 2);",
            true,
        ),
        (
            "pub fn f(v: &[i32]) -> Vec<i32> {\n    v.iter().filter(|x| COND).copied().collect()\n}\n",
            "**x > 5",
            "**x >= 5",
            "assert_eq!(app::f(&[6, 5])[0], 6);",
            false,
        ),
        (
            "pub fn f(v: &[i32]) -> Vec<i32> {\n    v.iter().filter(|x| COND).copied().collect()\n}\n",
            "**x > 5",
            "**x >= 5",
            "assert_eq!(app::f(&[6, 5]).first(), Some(&6));",
            false,
        ),
        (
            "pub fn f(v: &[i32]) -> Vec<i32> {\n    v.iter().filter(|x| COND).copied().collect()\n}\n",
            "**x > 5",
            "**x >= 5",
            "assert_eq!(app::f(&[6, 5]).is_empty(), false);",
            false,
        ),
        (
            "pub fn f(v: &[i32]) -> Vec<i32> {\n    v.iter().filter(|x| COND).copied().collect()\n}\n",
            "**x > 5",
            "**x >= 5",
            "let r = app::f(&[6, 5]);\n    assert_eq!(r[0], 6);",
            false,
        ),
    ] {
        let classes = classes_beside(owner, old, new, body, &[])?;
        assert_eq!(
            classes.iter().any(|(_, class)| class == "exposed"),
            exposed,
            "{new}, {body}: {classes:?}"
        );
    }
    Ok(())
}

/// #21440: an operand that the edit added or dropped is judged at the call.
#[test]
fn an_added_or_dropped_operand_is_judged_at_the_call() -> Result<(), String> {
    let owner = "pub fn f(a: i32, n: i32) -> i32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";
    let one_line = "pub fn f(a: i32, n: i32) -> i32 {\n    if COND { 1 } else { 2 }\n}\n";
    for (owner, old, new, body, exposed) in [
        (
            owner,
            "a > 0",
            "a > 0 && n > 5",
            "assert_eq!(app::f(1, 5), 2);",
            true,
        ),
        (
            owner,
            "a > 0",
            "a > 0 && n > 5",
            "assert_eq!(app::f(0, 5), 2);",
            false,
        ),
        (
            owner,
            "a > 0",
            "a > 0 && n > 5",
            "assert_eq!(app::f(1, 6), 1);",
            false,
        ),
        (
            owner,
            "a > 0 || n > 5",
            "a > 0",
            "assert_eq!(app::f(0, 6), 2);",
            true,
        ),
        (
            owner,
            "a > 0 || n > 5",
            "a > 0",
            "assert_eq!(app::f(1, 6), 1);",
            false,
        ),
        (
            one_line,
            "a > 0",
            "a > 0 && n > 5",
            "assert_eq!(app::f(1, 5), 2);",
            true,
        ),
        (
            one_line,
            "a > 0",
            "a > 0 && n > 5",
            "assert_eq!(app::f(1, 6), 1);",
            false,
        ),
    ] {
        let class = predicate_class(owner, old, new, body)?;
        assert_eq!(
            class == "exposed",
            exposed,
            "{old} to {new}, {body}: {class}"
        );
    }
    Ok(())
}

/// #21446: a count of 1 or 2 that a test squeezes, rounds or prints by length
/// may give one value on both versions.
#[test]
fn a_masked_count_is_not_credited() -> Result<(), String> {
    let count = "pub fn f(v: &[i32]) -> usize {\n    let mut n = 0;\n    for x in v {\n        if COND {\n            n += 1;\n        }\n    }\n    n\n}\n";
    for (body, exposed) in [
        ("assert_eq!(app::f(&[6, 5]), 1);", true),
        ("assert_eq!(app::f(&[6, 5]) + 1, 2);", true),
        ("assert_eq!(app::f(&[6, 5]).to_string(), \"1\");", true),
        ("assert_eq!(app::f(&[6, 5]).clamp(0, 1), 1);", false),
        ("assert_eq!(app::f(&[6, 5]).min(1), 1);", false),
        ("assert_eq!(app::f(&[6, 5]).checked_sub(9), None);", false),
        (
            "assert_eq!([\"a\", \"b\", \"b\"][app::f(&[6, 5])], \"b\");",
            false,
        ),
        (
            "assert_eq!(format!(\"{}\", app::f(&[6, 5])).len(), 1);",
            false,
        ),
        ("let r = app::f(&[6, 5]);\n    assert_eq!(r / 3, 0);", false),
    ] {
        let class = predicate_class(count, "*x >= 5", "*x > 5", body)?;
        assert_eq!(class == "exposed", exposed, "{body}: {class}");
    }
    Ok(())
}

/// #21472: a changed `if` that sets a local which the function returns.
fn returned_local_class(result: &str, body: &str, expected: &str) -> Result<String, String> {
    predicate_class(
        &format!("pub fn cut(n: i32) -> {result} {{\n{body}\n    out\n}}\n"),
        "n >= 5",
        "n > 5",
        &format!("assert_eq!(app::cut(5), {expected});"),
    )
}

#[test]
fn an_if_that_sets_the_returned_local_is_cleared_by_a_boundary_test() -> Result<(), String> {
    for (result, body, expected) in [
        (
            "&'static str",
            "    let mut out = \"low\";\n    if COND {\n        out = \"high\";\n    }",
            "\"low\"",
        ),
        (
            "i32",
            "    let mut out = n * 2;\n    if COND {\n        out += 5;\n    }",
            "10",
        ),
        (
            "Vec<i32>",
            "    let mut out = vec![1];\n    if COND {\n        out.push(n);\n    }",
            "vec![1]",
        ),
        ("i32", "    let out = if COND { 2 } else { 1 };", "1"),
    ] {
        let class = returned_local_class(result, body, expected)?;
        assert_eq!(class, "exposed", "{body}");
    }
    Ok(())
}

#[test]
fn a_clamped_local_is_not_cleared_at_the_limit() -> Result<(), String> {
    let class = returned_local_class(
        "i32",
        "    let mut out = n;\n    if COND {\n        out = 5;\n    }",
        "5",
    )?;
    assert_ne!(class, "exposed");
    Ok(())
}

/// #21472: `vec![1]` and `vec![1, 5]` share a part, and so do 10 and 15. A test
/// that reads only that part passes on both versions.
#[test]
fn a_part_of_the_returned_local_is_not_credited() -> Result<(), String> {
    let push = "pub fn cut(n: i32) -> Vec<i32> {\n    let mut out = vec![1];\n    if COND {\n        out.push(n);\n    }\n    out\n}\n";
    let text = "pub fn cut(n: i32) -> String {\n    let mut out = String::from(\"ab\");\n    if COND {\n        out.push_str(\"cd\");\n    }\n    out\n}\n";
    let add = "pub fn cut(n: i32) -> i32 {\n    let mut out = n * 2;\n    if COND {\n        out += 5;\n    }\n    out\n}\n";
    let sign =
        "pub fn cut(n: i32) -> i32 {\n    let out = if COND { 3 } else { -3 };\n    out\n}\n";
    for (owner, body, exposed) in [
        (push, "assert_eq!(app::cut(5).len(), 1);", true),
        (push, "assert_eq!(app::cut(5).last(), Some(&1));", true),
        (push, "assert_eq!(app::cut(5)[0], 1);", false),
        (push, "assert_eq!(app::cut(5).is_empty(), false);", false),
        (
            push,
            "let r = app::cut(5);\n    let want = r.clone();\n    assert_eq!(r, want);",
            false,
        ),
        (text, "assert_eq!(app::cut(5), \"ab\");", true),
        (text, "assert_eq!(&app::cut(5)[..2], \"ab\");", false),
        (
            text,
            "assert_eq!(app::cut(5).starts_with(\"a\"), true);",
            false,
        ),
        (add, "assert_eq!(app::cut(5) + 1, 11);", true),
        (add, "assert_eq!(app::cut(5) / 10, 1);", false),
        (add, "assert_eq!(app::cut(5).min(10), 10);", false),
        (sign, "assert_eq!(app::cut(5), -3);", true),
        (sign, "assert_eq!(app::cut(5).abs(), 3);", false),
        // What a closure of the test makes of the result is not read.
        (
            add,
            "let half = |x: i32| x / 10;\n    assert_eq!(half(app::cut(5)), 1);",
            false,
        ),
    ] {
        let class = predicate_class(owner, "n >= 5", "n > 5", body)?;
        assert_eq!(class == "exposed", exposed, "{body}: {class}");
    }
    Ok(())
}
