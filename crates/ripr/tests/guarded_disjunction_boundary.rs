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
    predicate_class_of(&after, &diff, test_body, beside)
}

/// The predicate finding's class for the crate whose library is `after`.
fn predicate_class_of(
    after: &str,
    diff: &str,
    test_body: &str,
    beside: &[(&str, &str)],
) -> Result<String, String> {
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
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["family"] == "predicate")
        .and_then(|finding| finding["classification"].as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("no predicate finding: {json}"))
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
    let class = predicate_class_of(after, diff, "assert_eq!(app::cut(100, true), 2);", &[])?;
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
