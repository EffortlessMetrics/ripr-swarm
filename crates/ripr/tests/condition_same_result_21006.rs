//! #21006: a changed comparison in a method read `exposed` from an assertion
//! that reaches its boundary with a receiver for which both versions return one
//! value (`if n >= 5 || self.k > 0`, asserted at 5 on `C { k: 1 }`). The test
//! passes on both, so it observes nothing of the change. A receiver that lets
//! the comparison decide keeps its credit.
//!
//! Each row is one method and one test. `cargo test` ran every row on both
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
        "(&self, n: u64) -> u64",
        "if @ || self.k > 0 {\n            1\n        } else {\n            0\n        }",
        ["n > 5", "n >= 5"],
        "let c = C { k: 1 };\n        assert_eq!(c.F(5), 1);",
    ),
    (
        Alike,
        "(&self, n: u64) -> u64",
        "if self.k == 0 {\n            return 0;\n        }\n        if @ {\n            return 1;\n        }\n        2",
        ["n > 5", "n >= 5"],
        "let c = C { k: 0 };\n        assert_eq!(c.F(5), 0);",
    ),
    (
        Alike,
        "(&self, n: u64) -> u64",
        "if self.k == 0 {\n            if @ {\n                return 1;\n            }\n        }\n        7",
        ["n > 5", "n >= 5"],
        "let c = C { k: 1 };\n        assert_eq!(c.F(5), 7);",
    ),
    (
        Alike,
        "(&self, n: u64) -> Option<u64>",
        "if @ { Some(self.k) } else { Some(3) }",
        ["n > 5", "n >= 5"],
        "let c = C { k: 3 };\n        assert_eq!(c.F(5), Some(3));",
    ),
    (
        Alike,
        "(&self, n: u64) -> u64",
        "if @ { self.k.min(3) } else { 3 }",
        ["n > 5", "n >= 5"],
        "let c = C { k: 9 };\n        assert_eq!(c.F(5), 3);",
    ),
    (
        Apart,
        "(&self, n: u64) -> u64",
        "if @ || self.k > 0 {\n            1\n        } else {\n            0\n        }",
        ["n > 5", "n >= 5"],
        "let c = C { k: 0 };\n        assert_eq!(c.F(5), 1);",
    ),
    (
        Apart,
        "(&self, n: u64) -> u64",
        "if self.k == 0 {\n            return 0;\n        }\n        if @ {\n            return 1;\n        }\n        2",
        ["n > 5", "n >= 5"],
        "let c = C { k: 1 };\n        assert_eq!(c.F(5), 1);",
    ),
    (
        Apart,
        "(&self, n: u64) -> u64",
        "if self.k == 0 {\n            if @ {\n                return 1;\n            }\n        }\n        7",
        ["n > 5", "n >= 5"],
        "let c = C { k: 0 };\n        assert_eq!(c.F(5), 1);",
    ),
    (
        Apart,
        "(&self, n: u64) -> Option<u64>",
        "if @ { Some(self.k) } else { Some(3) }",
        ["n > 5", "n >= 5"],
        "let c = C { k: 4 };\n        assert_eq!(c.F(5), Some(4));",
    ),
    (
        Apart,
        "(&self, n: u64) -> u64",
        "if @ { self.k.min(3) } else { 3 }",
        ["n > 5", "n >= 5"],
        "let c = C { k: 1 };\n        assert_eq!(c.F(5), 1);",
    ),
    (
        Apart,
        "(&self, n: u64) -> u64",
        "if self.k == 0 {\n            return 0;\n        }\n        if @ {\n            return 1;\n        }\n        2",
        ["n > 5", "n >= 5"],
        "let c = C { k: 0 };\n        assert_eq!(c.F(5), 0);\n        let c = C { k: 1 };\n        assert_eq!(c.F(5), 1);",
    ),
    // A method the body calls is not read, so the reading stays as it was.
    (
        Apart,
        "(&self, n: u64) -> u64",
        "if self.idle() {\n            return 0;\n        }\n        if @ {\n            return 1;\n        }\n        2",
        ["n > 5", "n >= 5"],
        "let c = C { k: 1 };\n        assert_eq!(c.F(5), 1);",
    ),
];

const TYPES: &str = "pub struct C {
    pub k: u64,
}

impl C {
    pub fn idle(&self) -> bool {
        self.k == 0
    }
}

";

fn library(version: usize) -> String {
    let mut source = String::from(TYPES);
    for (index, (_, signature, body, change, _)) in ROWS.iter().enumerate() {
        let body = body.replace('@', change[version]);
        source.push_str(&format!(
            "impl C {{\n    pub fn owner_{index}{signature} {{\n        {body}\n    }}\n}}\n\n"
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
fn a_condition_both_versions_agree_after_is_not_credited() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-condition-21006-{}", std::process::id()));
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
        let method = format!("impl C::{owner}");
        let classes: Vec<&str> = findings
            .iter()
            .filter(|finding| {
                let text = |path: &str| finding.pointer(path).and_then(Value::as_str);
                text("/probe/family") == Some("predicate")
                    && text("/canonical_gap/owner") == Some(method.as_str())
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
