//! #21370: `&&` changed to `||` read `exposed` beside `assert!(!f(0, false))`.
//! Both operands are false there, so both versions return `false` and the test
//! observes nothing. The two operators differ only where exactly one operand is
//! true, and a test of such an input keeps its credit. The same holds for `||`
//! changed to `&&` and two true operands.
//!
//! Each row is one function and one test. `cargo test` ran every row on both
//! versions when the table was written: the `Alike` tests pass on both and the
//! `Apart` tests fail on the old one.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// The asserted value is the same on both versions.
    Alike,
    /// The assertion tells the versions apart.
    Apart,
}
use Reading::{Alike, Apart};

/// The old and the new operator.
type Edit = [&'static str; 2];
const TO_OR: Edit = ["&&", "||"];
const TO_AND: Edit = ["||", "&&"];

/// The owners, with `@` for the changed operator.
const OVER: &str = "(x: i64, flag: bool) -> bool {\n    x > 100 @ flag\n}";
const ENDS: &str = "(s: &str) -> bool {\n    s.starts_with('a') @ s.ends_with('z')\n}";
const NOT: &str = "(a: bool, b: bool) -> bool {\n    !(a @ b)\n}";

/// The edit, the owner, and the test's statements with `F` for the owner's name.
type Row = (Reading, Edit, &'static str, &'static str);

const ROWS: &[Row] = &[
    (Alike, TO_OR, OVER, "assert!(!F(0, false));"),
    (Alike, TO_OR, OVER, "assert!(F(200, true));"),
    (Alike, TO_OR, OVER, "assert!(!F(0, false), \"small\");"),
    (Alike, TO_OR, OVER, "assert_eq!(F(0, false), false);"),
    (Alike, TO_OR, OVER, "assert_eq!(F(200, true), true);"),
    (
        Alike,
        TO_OR,
        OVER,
        "let got = F(0, false);\n        assert!(!got);",
    ),
    (
        Alike,
        TO_OR,
        OVER,
        "assert!(!F(0, false));\n        assert!(F(200, true));",
    ),
    (Alike, TO_AND, OVER, "assert!(!F(0, false));"),
    (Alike, TO_AND, OVER, "assert!(F(200, true));"),
    (Alike, TO_AND, OVER, "assert!(!F(0, false), \"small\");"),
    (Alike, TO_AND, OVER, "assert_eq!(F(0, false), false);"),
    (Alike, TO_AND, OVER, "assert_eq!(F(200, true), true);"),
    (
        Alike,
        TO_AND,
        OVER,
        "let got = F(0, false);\n        assert!(!got);",
    ),
    (
        Alike,
        TO_AND,
        OVER,
        "assert!(!F(0, false));\n        assert!(F(200, true));",
    ),
    (Alike, TO_OR, ENDS, "assert!(!F(\"mm\"));"),
    (Alike, TO_OR, NOT, "assert!(F(false, false));"),
    (Alike, TO_AND, ENDS, "assert!(!F(\"mm\"));"),
    (Alike, TO_AND, NOT, "assert!(F(false, false));"),
    (Apart, TO_OR, OVER, "assert!(F(0, true));"),
    (
        Apart,
        TO_OR,
        OVER,
        "assert!(!F(0, false));\n        assert!(F(200, false));",
    ),
    (Apart, TO_AND, OVER, "assert!(!F(200, false));"),
    (Apart, TO_AND, OVER, "assert_eq!(F(200, false), false);"),
    (
        Apart,
        TO_AND,
        OVER,
        "assert!(!F(0, false));\n        assert!(!F(200, false));",
    ),
];

fn library(version: usize) -> String {
    let mut source = String::new();
    for (index, (_, edit, owner, _)) in ROWS.iter().enumerate() {
        let owner = owner.replace('@', edit[version]);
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
fn an_operator_both_versions_agree_on_is_not_credited() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-connective-21370-{}", std::process::id()));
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
                        .is_some_and(|family| family == "return_value")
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
