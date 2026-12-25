//! #21262: a test looks at the changed result only through a `match`, a
//! closure, `contains` or a printed text that comes out the same on both
//! versions, and kept `exposed`. `f(10).map(|n| n + 1).unwrap_or(11)` is 11
//! whether `n > 10` or `n >= 10` decides, so the test observes nothing of the
//! change. A look that tells the versions apart keeps its credit.
//!
//! Each row is one function and one test. `cargo test` ran every row on both
//! versions when the table was written: the `Alike` tests pass on both and the
//! `Apart` tests fail on the new one.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// The compared value is the same on both versions.
    Alike,
    /// The assertion tells the versions apart.
    Apart,
}
use Reading::{Alike, Apart};

/// The owners, with `@` for the changed comparison.
const BOOL: &str = "(n: u32) -> bool {\n    n @ 10\n}";
const MAYBE: &str = "(n: u32) -> Option<u32> {\n    if n @ 10 { Some(n) } else { None }\n}";
const OUTCOME: &str =
    "(n: u32) -> Result<u32, String> {\n    if n @ 10 { Err(n.to_string()) } else { Ok(n) }\n}";
const NAMED: &str =
    "(n: u32) -> String {\n    if n @ 10 { \"high\".to_string() } else { \"low\".to_string() }\n}";

/// The owner, and the test's statements with `F` for the owner's name.
type Row = (Reading, &'static str, &'static str);

const ROWS: &[Row] = &[
    (
        Alike,
        BOOL,
        "let r = match F(10) { true => 1, false => 1 };\n        assert_eq!(r, 1);",
    ),
    (
        Apart,
        BOOL,
        "let r = match F(10) { true => 1, false => 2 };\n        assert_eq!(r, 2);",
    ),
    (
        Alike,
        MAYBE,
        "let r = match F(10) { Some(n) => n, None => 10 };\n        assert_eq!(r, 10);",
    ),
    (
        Apart,
        MAYBE,
        "let r = match F(10) { Some(n) => n, None => 3 };\n        assert_eq!(r, 3);",
    ),
    (
        Alike,
        OUTCOME,
        "let r = match F(10) { Ok(n) => n, Err(_) => 10 };\n        assert_eq!(r, 10);",
    ),
    (
        Apart,
        OUTCOME,
        "let r = match F(10) { Ok(n) => n, Err(_) => 3 };\n        assert_eq!(r, 10);",
    ),
    (
        Alike,
        MAYBE,
        "assert_eq!(F(10).map(|n| n + 1).unwrap_or(11), 11);",
    ),
    (
        Apart,
        MAYBE,
        "assert_eq!(F(10).map(|n| n + 1).unwrap_or(0), 0);",
    ),
    (
        Alike,
        MAYBE,
        "assert_eq!(F(10).and_then(|n| Some(n + 1)).unwrap_or(11), 11);",
    ),
    (
        Apart,
        MAYBE,
        "assert_eq!(F(10).and_then(|n| Some(n + 1)).unwrap_or(0), 0);",
    ),
    (
        Alike,
        MAYBE,
        "assert_eq!(F(10).is_some_and(|n| n > 10), false);",
    ),
    (
        Apart,
        MAYBE,
        "assert_eq!(F(10).is_some_and(|n| n > 9), false);",
    ),
    (
        Alike,
        OUTCOME,
        "assert_eq!(F(10).unwrap_or_else(|_| 10), 10);",
    ),
    (
        Apart,
        OUTCOME,
        "assert_eq!(F(10).unwrap_or_else(|_| 3), 10);",
    ),
    (
        Alike,
        OUTCOME,
        "assert_eq!(F(10).map(|n| n / 20).unwrap_or(0), 0);",
    ),
    (
        Apart,
        OUTCOME,
        "assert_eq!(F(10).map(|n| n / 5).unwrap_or(0), 2);",
    ),
    (
        Alike,
        NAMED,
        "assert_eq!([\"low\", \"high\"].contains(&F(10).as_str()), true);",
    ),
    (
        Apart,
        NAMED,
        "assert_eq!([\"low\", \"mid\"].contains(&F(10).as_str()), true);",
    ),
    (
        Alike,
        BOOL,
        "let s = format!(\"{:?}\", F(10));\n        assert_eq!(s.is_empty(), false);",
    ),
    (
        Apart,
        BOOL,
        "let s = format!(\"{:?}\", F(10));\n        assert_eq!(s, \"false\");",
    ),
];

fn library(version: usize) -> String {
    let comparison = [">", ">="][version];
    let mut source = String::new();
    for (index, (_, owner, _)) in ROWS.iter().enumerate() {
        let owner = owner.replace('@', comparison);
        source.push_str(&format!("pub fn owner_{index}{owner}\n\n"));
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
fn a_result_both_versions_hide_is_not_credited() -> Result<(), String> {
    let root =
        std::env::temp_dir().join(format!("ripr-hidden-result-21262-{}", std::process::id()));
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
    // Each row changes one line, in the order of the table.
    let changed: Vec<usize> = before
        .lines()
        .zip(after.lines())
        .enumerate()
        .filter(|(_, (old, new))| old != new)
        .map(|(at, _)| at + 1)
        .collect();
    assert_eq!(changed.len(), ROWS.len(), "one changed line in each row");
    let mut wrong = Vec::new();
    for (index, ((reading, .., test), line)) in ROWS.iter().zip(changed).enumerate() {
        let owner = format!("owner_{index}");
        let classes: Vec<&str> = findings
            .iter()
            .filter(|finding| {
                finding.pointer("/probe/line").and_then(Value::as_u64) == Some(line as u64)
                    && finding
                        .pointer("/probe/family")
                        .and_then(Value::as_str)
                        .is_some_and(|family| family == "predicate")
            })
            .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
            .collect();
        let expected = match reading {
            Alike => "weakly_exposed",
            Apart => "exposed",
        };
        if classes.is_empty() || classes.iter().any(|class| *class != expected) {
            wrong.push(format!("{owner} {test}: {classes:?}, expected {expected}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
