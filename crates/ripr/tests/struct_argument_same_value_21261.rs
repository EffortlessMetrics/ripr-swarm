//! #21261: a changed function that takes a struct kept `exposed` from a test
//! that passes on both versions. `c.k * 2` changed to `c.k + 2` gives 4 for
//! `f(&C { k: 2, .. })` either way, so the test observes nothing of the
//! change. The same test with `k: 5` tells the versions apart and keeps its
//! credit.
//!
//! Each row is one function and one test. `cargo test` ran every row on both
//! versions when the table was written: the `Alike` tests pass on both and the
//! `Apart` tests fail on the old one.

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

/// The owner's parameters and return type (`method` for one inside `impl C`),
/// its body with `@` for the changed expression, and the test's statements
/// with `F` for the owner's name.
type Row = (Reading, &'static str, &'static str, &'static str);

const ROWS: &[Row] = &[
    (
        Alike,
        "(c: &C) -> u64",
        "let n = c.k;\n    @",
        "assert_eq!(F(&C { k: 2, log: vec![], tag: None }), 4);",
    ),
    (
        Apart,
        "(c: &C) -> u64",
        "let n = c.k;\n    @",
        "assert_eq!(F(&C { k: 5, log: vec![], tag: None }), 7);",
    ),
    (
        Alike,
        "(c: C) -> u64",
        "let n = c.k;\n    @",
        "assert_eq!(F(C { k: 2, log: vec![], tag: None }), 4);",
    ),
    (
        Apart,
        "(c: C) -> u64",
        "let n = c.k;\n    @",
        "assert_eq!(F(C { k: 5, log: vec![], tag: None }), 7);",
    ),
    (
        Alike,
        "(c: &C) -> u64",
        "let n = c.k;\n    @",
        "let c = C::new(2);\n        assert_eq!(F(&c), 4);",
    ),
    (
        Apart,
        "(c: &C) -> u64",
        "let n = c.k;\n    @",
        "let c = C::new(5);\n        assert_eq!(F(&c), 7);",
    ),
    (
        Alike,
        "(c: &C) -> Option<u64>",
        "let n = c.k;\n    Some(@)",
        "assert_eq!(F(&C::new(2)), Some(4));",
    ),
    (
        Apart,
        "(c: &C) -> Option<u64>",
        "let n = c.k;\n    Some(@)",
        "assert_eq!(F(&C::new(5)), Some(7));",
    ),
    (
        Alike,
        "(a: &C, b: &C) -> u64",
        "let n = a.k.max(b.k);\n    @",
        "assert_eq!(F(&C::new(1), &C::new(2)), 4);",
    ),
    (
        Apart,
        "(a: &C, b: &C) -> u64",
        "let n = a.k.max(b.k);\n    @",
        "assert_eq!(F(&C::new(1), &C::new(5)), 7);",
    ),
    (
        Alike,
        "(c: &mut C, n: u64)",
        "c.log.push(@);",
        "let mut c = C::new(0);\n        F(&mut c, 2);\n        assert_eq!(c.log, vec![4]);",
    ),
    (
        Apart,
        "(c: &mut C, n: u64)",
        "c.log.push(@);",
        "let mut c = C::new(0);\n        F(&mut c, 5);\n        assert_eq!(c.log, vec![7]);",
    ),
    (
        Alike,
        "(c: &mut C, n: u64)",
        "c.log.push(@);",
        "let mut c = C::new(0);\n        F(&mut c, 2);\n        assert_eq!(c, C { k: 0, log: vec![4], tag: None });",
    ),
    (
        Apart,
        "(c: &mut C, n: u64)",
        "c.log.push(@);",
        "let mut c = C::new(0);\n        F(&mut c, 5);\n        assert_eq!(c, C { k: 0, log: vec![7], tag: None });",
    ),
    (
        Alike,
        "(c: &mut C, n: u64)",
        "c.log.push(@);\n    c.k += 1;",
        "let mut c = C { k: 0, log: vec![], tag: Some(1) };\n        F(&mut c, 2);\n        assert_eq!(c.log, vec![4]);",
    ),
    (
        Apart,
        "(c: &mut C, n: u64)",
        "c.log.push(@);\n    c.k += 1;",
        "let mut c = C { k: 0, log: vec![], tag: Some(1) };\n        F(&mut c, 5);\n        assert_eq!(c.log, vec![7]);",
    ),
    (
        Alike,
        "method (&self, c: &C) -> u64",
        "let n = c.k;\n    @",
        "assert_eq!(C::new(1).F(&C::new(2)), 4);",
    ),
    (
        Apart,
        "method (&self, c: &C) -> u64",
        "let n = c.k;\n    @",
        "assert_eq!(C::new(1).F(&C::new(5)), 7);",
    ),
];

const TYPES: &str = "#[derive(Clone, Debug, PartialEq)]
pub struct C {
    pub k: u64,
    pub log: Vec<u64>,
    pub tag: Option<u8>,
}

impl C {
    pub fn new(k: u64) -> Self {
        C { k, log: vec![], tag: None }
    }
}

";

fn library(version: usize) -> String {
    let mut source = String::from(TYPES);
    for (index, (_, signature, body, _)) in ROWS.iter().enumerate() {
        let body = body.replace('@', ["n * 2", "n + 2"][version]);
        source.push_str(&match signature.strip_prefix("method ") {
            Some(signature) => {
                format!("impl C {{\n    pub fn owner_{index}{signature} {{\n    {body}\n}}\n}}\n\n")
            }
            None => format!("pub fn owner_{index}{signature} {{\n    {body}\n}}\n\n"),
        });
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
fn a_struct_argument_both_versions_agree_on_is_not_credited() -> Result<(), String> {
    let root =
        std::env::temp_dir().join(format!("ripr-struct-argument-21261-{}", std::process::id()));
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
                        .is_some_and(|family| matches!(family, "return_value" | "side_effect"))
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
