//! #21535: a one-line guard (`if n < 5 { return Err(E::Low); }`) has two
//! findings, one for its condition and one for the error it returns. Where only
//! the condition moved, a test that asserts the error away from the boundary
//! passes on both versions, and still credited the error finding.
//!
//! Each row is one function and one test. `cargo test` ran every row on both
//! versions when the table was written: the `Alike` tests pass on both and the
//! `Apart` tests fail on the old one.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// The test passes on both versions.
    Alike,
    /// The assertion tells the versions apart.
    Apart,
}
use Reading::{Alike, Apart};

/// The owner's parameters and return type, its body with `@` for the changed
/// expression, that expression before and after, and the test statements with
/// `F` for the owner's name.
type Row = (
    Reading,
    &'static str,
    &'static str,
    [&'static str; 2],
    &'static str,
);

const ROWS: &[Row] = &[
    (
        Alike,
        "(n: i32) -> Result<i32, E>",
        "if n @ { return Err(E::Low); }\n    Ok(n)",
        ["< 5", "<= 5"],
        "assert_eq!(F(1), Err(E::Low));",
    ),
    (
        Alike,
        "(n: i32) -> Result<i32, E>",
        "if n @ { return Err(E::Low); }\n    Ok(n)",
        ["< 5", "<= 5"],
        "assert_eq!(F(1), Err(E::Low));\n        assert_eq!(F(9), Ok(9));",
    ),
    (
        Apart,
        "(n: i32) -> Result<i32, E>",
        "if n @ { return Err(E::Low); }\n    Ok(n)",
        ["< 5", "<= 5"],
        "assert_eq!(F(5), Err(E::Low));",
    ),
    (
        Alike,
        "(n: i32) -> Result<i32, E>",
        "if n @ { Err(E::Low) } else { Ok(n) }",
        ["< 5", "<= 5"],
        "assert_eq!(F(1), Err(E::Low));",
    ),
    (
        Apart,
        "(n: i32) -> Result<i32, E>",
        "if n @ { Err(E::Low) } else { Ok(n) }",
        ["< 5", "<= 5"],
        "assert_eq!(F(1), Err(E::Low));\n        assert_eq!(F(5), Err(E::Low));",
    ),
    (
        Alike,
        "(n: i32) -> Result<i32, E>",
        "let v = if n @ { Err(E::Low) } else { Ok(n) };\n    v",
        ["< 5", "<= 5"],
        "assert_eq!(F(1), Err(E::Low));",
    ),
    (
        Alike,
        "(a: i32, n: i32) -> Result<i32, E>",
        "if a > 0 @ n < 5 { return Err(E::Low); }\n    Ok(n)",
        ["&&", "||"],
        "assert_eq!(F(1, 1), Err(E::Low));",
    ),
    (
        Apart,
        "(a: i32, n: i32) -> Result<i32, E>",
        "if a > 0 @ n < 5 { return Err(E::Low); }\n    Ok(n)",
        ["&&", "||"],
        "assert_eq!(F(0, 1), Err(E::Low));",
    ),
    (
        Alike,
        "(n: i32) -> Result<i32, E>",
        "if n < 5 { Err(E::Low) } else { Ok(n @) }",
        ["* 2", "* 3"],
        "assert_eq!(F(1), Err(E::Low));",
    ),
    (
        Alike,
        "(n: i32) -> Result<i32, String>",
        "if n @ { return Err(\"low\".to_string()); }\n    Ok(n)",
        ["< 5", "<= 5"],
        "assert_eq!(F(1), Err(\"low\".to_string()));",
    ),
    (
        Alike,
        "(v: &[i32], at: usize) -> Option<i32>",
        "v.get(@).copied()",
        ["at", "at + 1"],
        "assert_eq!(F(&[5], 3), None);",
    ),
    (
        Apart,
        "(v: &[i32], at: usize) -> Option<i32>",
        "v.get(@).copied()",
        ["at", "at + 1"],
        "assert_eq!(F(&[5, 6], 0), Some(6));",
    ),
    (
        Alike,
        "(v: &mut Vec<i32>, n: i32)",
        "v.@;",
        ["push(n)", "insert(0, n)"],
        "let mut v = vec![];\n        F(&mut v, 2);\n        assert_eq!(v, vec![2]);",
    ),
    (
        Apart,
        "(v: &mut Vec<i32>, n: i32)",
        "v.@;",
        ["push(n)", "insert(0, n)"],
        "let mut v = vec![1];\n        F(&mut v, 2);\n        assert_eq!(v, vec![2, 1]);",
    ),
    (
        Alike,
        "(n: i32) -> Option<i32>",
        "@",
        ["n.checked_add(1)", "Some(n.wrapping_add(1))"],
        "assert_eq!(F(1), Some(2));",
    ),
    (
        Apart,
        "(n: i32) -> Option<i32>",
        "@",
        ["n.checked_add(1)", "Some(n.wrapping_add(1))"],
        "assert_eq!(F(i32::MAX), Some(i32::MIN));",
    ),
    (
        Alike,
        "(x: f64) -> f64",
        "@",
        ["x.powi(2)", "x * 2.0"],
        "assert_eq!(F(2.0), 4.0);",
    ),
    (
        Apart,
        "(x: f64) -> f64",
        "@",
        ["x.powi(2)", "x * 2.0"],
        "assert_eq!(F(3.0), 6.0);",
    ),
];

const TYPES: &str = "#[derive(Debug, PartialEq)]
pub enum E {
    Low,
}

";

fn library(version: usize) -> String {
    let mut source = String::from(TYPES);
    for (index, (_, signature, body, change, _)) in ROWS.iter().enumerate() {
        let body = body.replace('@', change[version]);
        source.push_str(&format!(
            "pub fn owner_{index}{signature} {{\n    {body}\n}}\n\n"
        ));
    }
    source.push_str("#[cfg(test)]\nmod tests {\n    use super::*;\n\n");
    for (index, (.., test)) in ROWS.iter().enumerate() {
        let test = test.replace("F(", &format!("owner_{index}("));
        source.push_str(&format!(
            "    #[test]\n    fn row_{index}() {{\n        {test}\n    }}\n\n"
        ));
    }
    source.push_str("}\n");
    source
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

/// A unified diff of the changed lines, without context.
fn patch(before: &str, after: &str) -> String {
    let mut patch =
        String::from("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n");
    for (at, (old, new)) in before.lines().zip(after.lines()).enumerate() {
        if old != new {
            let line = at + 1;
            patch.push_str(&format!("@@ -{line} +{line} @@\n-{old}\n+{new}\n"));
        }
    }
    patch
}

#[test]
fn an_error_that_did_not_change_is_read_with_its_guard() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-unchanged-error-{}", std::process::id()));
    let (before, after) = (library(0), library(1));
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write(&root.join("src/lib.rs"), &after)?;
    write(&root.join("change.patch"), &patch(&before, &after))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root"])
        .arg(&root)
        .arg("--diff")
        .arg(root.join("change.patch"))
        .args(["--format", "json"])
        .output()
        .map_err(|error| format!("run ripr: {error}"));
    let _ = std::fs::remove_dir_all(&root);
    let output = output?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "parse check report: {error}: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report
        .get("findings")
        .and_then(Value::as_array)
        .ok_or("report has no findings")?;
    let mut wrong = Vec::new();
    for (index, (reading, .., test)) in ROWS.iter().enumerate() {
        let owner = format!("owner_{index}");
        let classes: Vec<&str> = findings
            .iter()
            .filter(|finding| {
                let text = |path: &str| finding.pointer(path).and_then(Value::as_str);
                matches!(
                    text("/probe/family"),
                    Some("error_path" | "return_value" | "side_effect")
                ) && text("/canonical_gap/owner") == Some(owner.as_str())
            })
            .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
            .collect();
        let credited = classes.contains(&"exposed");
        if classes.is_empty() || credited != (*reading == Apart) {
            wrong.push(format!("{owner} {test}: {classes:?}, expected {reading:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
