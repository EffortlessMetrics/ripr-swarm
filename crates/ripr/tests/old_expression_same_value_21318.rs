//! #21318: a returned expression is replaced by one with the same value at the
//! tested input. The old one names another function, a constant in a module or
//! an `impl`, or stands in an `unsafe` block, which ripr did not read, so the
//! test kept `exposed`. A test whose input gives the two versions two values
//! keeps its credit, and so does one whose old value is not worked out.
//!
//! Each row is `fn owner(n: i32) -> i32` with the old returned expression, which
//! becomes `n * 3`, and the test `assert_eq!(owner(4), 12)`. `cargo test` ran
//! every row on both versions when the table was written: the `Alike` tests pass
//! on both and the `Apart` tests fail on the old one.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// The old expression is 12 too.
    Alike,
    /// The old expression has another value or panics.
    Apart,
}
use Reading::{Alike, Apart};

/// What the old expressions name. `moved` changes in the same diff, so its text
/// after the change does not say what the old expression was.
const SHARED: &str = "const EIGHT: i32 = 8;
fn helper(n: i32) -> i32 {
    n * 2 + EIGHT / 2
}
#[inline]
fn stepped(n: i32) -> i32 {
    let double = n * 2;
    if double > 6 {
        return double + 4;
    }
    0
}
fn through(n: i32) -> i32 {
    helper(n)
}
fn counted(n: i32) -> i32 {
    if n == 0 { 8 } else { counted(n - 1) + 1 }
}
fn other(n: i32) -> i32 {
    n * 2 + 5
}
fn strict(n: i32) -> i32 {
    assert!(n > 5);
    n + 8
}
fn moved(n: i32) -> i32 {
    n + @
}
struct Rate;
impl Rate {
    const STEP: i32 = 8;
    fn of(n: i32) -> i32 {
        n + 8
    }
}
mod limits {
    pub const LOW: i32 = 8;
    pub const HIGH: i32 = 9;
    pub fn raised(n: i32) -> i32 {
        n + 8
    }
}

";

const ROWS: &[(Reading, &str)] = &[
    (Alike, "(n - 16).abs()"),
    (Alike, "n + EIGHT"),
    (Alike, "helper(n)"),
    (Alike, "stepped(n)"),
    (Alike, "through(n)"),
    (Alike, "counted(n)"),
    (Alike, "limits::raised(n)"),
    (Alike, "Rate::of(n)"),
    (Alike, "n + Rate::STEP"),
    (Alike, "n + limits::LOW"),
    (Alike, "n + i32::from(8u8)"),
    (Alike, "unsafe { n + 8 }"),
    (Apart, "(n - 17).abs()"),
    (Apart, "n + EIGHT + 1"),
    (Apart, "helper(n) + 1"),
    (Apart, "other(n)"),
    (Apart, "counted(n + 1)"),
    (Apart, "strict(n)"),
    (Apart, "moved(n)"),
    (Apart, "limits::raised(n + 1)"),
    (Apart, "Rate::of(n) - 1"),
    (Apart, "n - Rate::STEP"),
    (Apart, "n + limits::HIGH"),
    (Apart, "n + i32::from(9u8)"),
    (Apart, "unsafe { n + 9 }"),
];

fn library(version: usize) -> String {
    let mut source = SHARED.replace('@', ["9", "8"][version]);
    for (index, (_, old)) in ROWS.iter().enumerate() {
        let tail = [*old, "n * 3"][version];
        source.push_str(&format!(
            "pub fn owner_{index}(n: i32) -> i32 {{\n    {tail}\n}}\n\n"
        ));
    }
    source.push_str("#[cfg(test)]\nmod tests {\n    use super::*;\n\n");
    for index in 0..ROWS.len() {
        source.push_str(&format!(
            "    #[test]\n    fn row_{index}() {{\n        assert_eq!(owner_{index}(4), 12);\n    }}\n\n"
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
fn an_old_expression_with_the_tested_value_is_not_credited() -> Result<(), String> {
    let root =
        std::env::temp_dir().join(format!("ripr-old-expression-21318-{}", std::process::id()));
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
    for (index, (reading, old)) in ROWS.iter().enumerate() {
        let owner = format!("pub fn owner_{index}(");
        let line = after
            .lines()
            .position(|line| line.starts_with(&owner))
            .ok_or("every row has its function")?
            + 2;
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
            wrong.push(format!("{old}: {classes:?}, expected {expected}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
