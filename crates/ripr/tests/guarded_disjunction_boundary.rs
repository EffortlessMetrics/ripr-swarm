//! #20206: in `if flag || price >= 100` the comparison decides the result
//! only when `flag` is false. A boundary test that passes `flag = true`
//! takes the branch on either version of a `>` to `>=` edit, so it must not
//! read `exposed`; the same call with `flag = false` tells the versions
//! apart and keeps `exposed`.
//!
//! The reading only withholds, and only when every call of the owner in the
//! workspace spells the guards and the compared value as literals; any
//! other shape keeps the verdict it had.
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
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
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
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), &after).map_err(|error| error.to_string())?;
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
fn a_disjunction_the_rule_cannot_place_keeps_its_verdict() -> Result<(), String> {
    // Each of these tells the versions apart, and each is outside the rule:
    // an operand that is not a plain parameter, a guard or a compared
    // argument that is not a literal, an earlier branch, an edit that
    // changes a guard, a second call that does decide (spelled plainly, with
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

/// #21472: a changed `if` that sets a local which the function returns.
fn returned_local_class(result: &str, body: &str, expected: &str) -> Result<String, String> {
    predicate_class(
        &format!("pub fn cut(n: i32) -> {result} {{\n{body}\n    out\n}}\n"),
        "n >= 5",
        "n > 5",
        &format!("assert_eq!(cut(5), {expected});"),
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
