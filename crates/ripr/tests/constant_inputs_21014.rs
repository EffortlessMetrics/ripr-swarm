//! #21014: an assertion with one value on both versions credited the change
//! when a constant or a guarded `match` arm took part in it (`n * 2` changed to
//! `n + 2`, asserted as `f(TWO) == 4`). The test passes on both, so it observes
//! nothing of the change. A constant that keeps the versions apart keeps its
//! credit, and so does one the diff changes too.
//!
//! Each row is one function and one test. `cargo test` ran every row on both
//! versions when the table was written: the `Alike` tests pass on both and the
//! `Apart` tests fail on the old one.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// The owner builds one value on both versions.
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
        "(n: u64) -> u64",
        "@",
        ["n * 2", "n + 2"],
        "const X: u64 = 2;\n        assert_eq!(F(X), 4);",
    ),
    (
        Alike,
        "(n: u64) -> u64",
        "@",
        ["n * 2", "n + 2"],
        "assert_eq!(F(TWO), 4);",
    ),
    (
        Alike,
        "(n: u64) -> u64",
        "@ + LEN.len() as u64",
        ["n * 2", "n + 2"],
        "assert_eq!(F(2), 6);",
    ),
    (
        Alike,
        "(n: u64) -> String",
        "format!(\"{}{}\", PRE, @)",
        ["n * 2", "n + 2"],
        "assert_eq!(F(2), \"x4\");",
    ),
    (
        Alike,
        "(n: u64) -> u64",
        "n.min(u64::MAX) @",
        ["* 2", "+ 2"],
        "assert_eq!(F(2), 4);",
    ),
    (
        Alike,
        "(n: u64, m: u64) -> u64",
        "if @ {\n        5\n    } else {\n        m\n    }",
        ["n > LIMIT", "n >= LIMIT"],
        "assert_eq!(F(5, 5), 5);",
    ),
    (
        Alike,
        "(n: u64, m: u64) -> u64",
        "match n {\n        x if @ => 1,\n        5 => m,\n        _ => 0,\n    }",
        ["x > 5", "x >= 5"],
        "assert_eq!(F(5, 1), 1);",
    ),
    (
        Apart,
        "(n: u64) -> u64",
        "@",
        ["n * 2", "n + 2"],
        "const X: u64 = 5;\n        assert_eq!(F(X), 7);",
    ),
    (
        Apart,
        "(n: u64) -> u64",
        "@",
        ["n * 2", "n + 2"],
        "assert_eq!(F(LIMIT), 7);",
    ),
    (
        Apart,
        "(n: u64) -> u64",
        "@ + LEN.len() as u64",
        ["n * 2", "n + 2"],
        "assert_eq!(F(5), 9);",
    ),
    (
        Apart,
        "(n: u64) -> String",
        "format!(\"{}{}\", PRE, @)",
        ["n * 2", "n + 2"],
        "assert_eq!(F(5), \"x7\");",
    ),
    (
        Apart,
        "(n: u64) -> u64",
        "n.min(u64::MAX) @",
        ["* 2", "+ 2"],
        "assert_eq!(F(5), 7);",
    ),
    (
        Apart,
        "(n: u64, m: u64) -> u64",
        "if @ {\n        5\n    } else {\n        m + 0\n    }",
        ["n > LIMIT", "n >= LIMIT"],
        "assert_eq!(F(5, 6), 5);",
    ),
    (
        Apart,
        "(n: u64, m: u64) -> u64",
        "match n {\n        x if @ => 1,\n        5 => m + 0,\n        _ => 0,\n    }",
        ["x > 5", "x >= 5"],
        "assert_eq!(F(5, 3), 1);",
    ),
    // `n:>4` is not an expression, and asking for one stopped the check here.
    (
        Apart,
        "(n: u64) -> String",
        "format!(\"{n:>4}{}\", @)",
        ["n * 2", "n + 2"],
        "assert_eq!(F(5), \"   57\");",
    ),
    // The diff changes this constant too, so the old version returns 6.
    (
        Apart,
        "(n: u64) -> u64",
        "if @ {\n        5\n    } else {\n        MOVED\n    }",
        ["n > LIMIT", "n >= LIMIT"],
        "assert_eq!(F(5), 5);",
    ),
    // The test's own `STEP` is not the owner's.
    (
        Apart,
        "(n: u64) -> u64",
        "@ + STEP",
        ["n * 2", "n + 2"],
        "const STEP: u64 = 5;\n        assert_eq!(F(STEP), 10);",
    ),
    // The assertion reads the file's `SIDE`, not the one of the block above it.
    (
        Apart,
        "(n: u64) -> u64",
        "@",
        ["n * 3", "n + 2"],
        "{\n            const SIDE: u64 = 1;\n            let _ = SIDE;\n        }\n        assert_eq!(F(SIDE), 4);",
    ),
    (
        Alike,
        "(n: u64) -> u64",
        "@",
        ["n * 2", "n + 2"],
        "{\n            const X: u64 = 2;\n            assert_eq!(F(X), 4);\n        }",
    ),
    // The crate's own `skip` on a slice, not the one of an iterator.
    (
        Apart,
        "(v: &[i32]) -> Vec<i32>",
        "@",
        ["v.skip(1)", "v.skip(2)"],
        "assert_eq!(F(&[]), vec![2]);",
    ),
    (
        Apart,
        "(v: &[i32]) -> Vec<i32>",
        "v.iter().@.copied().collect()",
        ["skip(1)", "skip(2)"],
        "assert_eq!(F(&[4, 5]), vec![]);",
    ),
    (
        Alike,
        "(v: &[i32]) -> Vec<i32>",
        "v.iter().@.copied().collect()",
        ["take(2)", "take(3)"],
        "assert_eq!(F(&[4]), vec![4]);",
    ),
];

const CONSTANTS: &str = "pub const TWO: u64 = 2;
pub const SIDE: u64 = 2;
pub const STEP: u64 = 3;
pub const LIMIT: u64 = 5;
pub const LEN: &str = \"ab\";
pub const PRE: &str = \"x\";
pub trait Rows {
    fn skip(&self, count: usize) -> Vec<i32>;
}
impl Rows for [i32] {
    fn skip(&self, count: usize) -> Vec<i32> {
        vec![count as i32]
    }
}
";

fn library(version: usize) -> String {
    let mut source = String::from(CONSTANTS);
    source.push_str(&format!("pub const MOVED: u64 = {};\n\n", 6 - version));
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
fn a_constant_is_read_by_its_value() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-constant-21014-{}", std::process::id()));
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
                    Some("predicate" | "return_value" | "match_arm")
                ) && text("/canonical_gap/owner") == Some(owner.as_str())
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
