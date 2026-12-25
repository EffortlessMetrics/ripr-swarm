//! #20986: a changed write read `exposed` from an assertion on the written
//! value where both versions leave the same thing (`self.k *= 2;` changed to
//! `self.k += 2;`, run on `C { k: 2 }`). The test passes on both, so it
//! observes nothing of the change. An input that separates the versions keeps
//! its credit.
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

/// The owner's parameters and return type (`free` for one outside `impl C`),
/// its body with `@` for the changed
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
        "(&mut self)",
        "@;",
        ["self.k *= 2", "self.k += 2"],
        "let mut c = C { k: 2, log: vec![] };\n        c.F();\n        assert_eq!(c.k, 4);",
    ),
    (
        Alike,
        "(&mut self, n: u64)",
        "self.k = @;",
        ["n * 2", "n + 2"],
        "let mut c = C { k: 0, log: vec![] };\n        c.F(2);\n        assert_eq!(c.k, 4);",
    ),
    (
        Alike,
        "(&mut self, n: u64)",
        "self.log.push(@);",
        ["n * 2", "n + 2"],
        "let mut c = C { k: 0, log: vec![] };\n        c.F(2);\n        assert_eq!(c.log, vec![4]);",
    ),
    (
        Alike,
        "(&mut self, n: u64)",
        "let by = n.min(9);\n        self.k = @;",
        ["by * 2", "by + 2"],
        "let mut c = C { k: 0, log: vec![] };\n        c.F(2);\n        assert_eq!(c.k, 4);",
    ),
    (
        Alike,
        "free (v: &mut Vec<u64>, n: u64)",
        "v.push(@);",
        ["n * 2", "n + 2"],
        "let mut v = vec![1];\n        F(&mut v, 2);\n        assert_eq!(v, vec![1, 4]);",
    ),
    (
        Apart,
        "(&mut self)",
        "@;",
        ["self.k *= 2", "self.k += 2"],
        "let mut c = C { k: 5, log: vec![] };\n        c.F();\n        assert_eq!(c.k, 7);",
    ),
    (
        Apart,
        "(&mut self, n: u64)",
        "self.k = @;",
        ["n * 2", "n + 2"],
        "let mut c = C { k: 0, log: vec![] };\n        c.F(5);\n        assert_eq!(c.k, 7);",
    ),
    (
        Apart,
        "(&mut self, n: u64)",
        "self.log.push(@);",
        ["n * 2", "n + 2"],
        "let mut c = C { k: 0, log: vec![] };\n        c.F(5);\n        assert_eq!(c.log, vec![7]);",
    ),
    (
        Apart,
        "(&mut self, n: u64)",
        "let by = n.min(9);\n        self.k = @;",
        ["by * 2", "by + 2"],
        "let mut c = C { k: 0, log: vec![] };\n        c.F(12);\n        assert_eq!(c.k, 11);",
    ),
    (
        Apart,
        "free (v: &mut Vec<u64>, n: u64)",
        "v.push(@);",
        ["n * 2", "n + 2"],
        "let mut v = vec![1];\n        F(&mut v, 5);\n        assert_eq!(v, vec![1, 7]);",
    ),
    (
        Apart,
        "(&mut self)",
        "@;",
        ["self.k *= 2", "self.k += 2"],
        "let mut c = C { k: 2, log: vec![] };\n        c.F();\n        assert_eq!(c.k, 4);\n        c.F();\n        assert_eq!(c.k, 6);",
    ),
    (
        Alike,
        "(&mut self, n: u64)",
        "self.log.push(@);",
        ["n * 2", "n + 2"],
        "let mut c = C { k: 0, log: vec![] };\n        c.F(2);\n        assert_eq!(c, C { k: 0, log: vec![4] });",
    ),
    (
        Apart,
        "(&mut self, n: u64)",
        "self.log.push(@);",
        ["n * 2", "n + 2"],
        "let mut c = C { k: 0, log: vec![] };\n        c.F(5);\n        assert_eq!(c, C { k: 0, log: vec![7] });",
    ),
    (
        Apart,
        "(&mut self, n: u64)",
        "self.log.push(@);",
        ["n * 2", "n + 2"],
        "let mut c = C { k: 0, log: vec![] };\n        c.F(5);\n        assert_eq!(C { k: 0, log: vec![7] }, c);",
    ),
    (
        Apart,
        "free (c: &mut C, n: u64)",
        "c.log.push(@);",
        ["n * 2", "n + 2"],
        "let mut c = C { k: 0, log: vec![] };\n        F(&mut c, 5);\n        assert_eq!(c, C { k: 0, log: vec![7] });",
    ),
];

const TYPES: &str = "#[derive(Clone, Debug, PartialEq)]
pub struct C {
    pub k: u64,
    pub log: Vec<u64>,
}

";

fn library(version: usize) -> String {
    let mut source = String::from(TYPES);
    for (index, (_, signature, body, change, _)) in ROWS.iter().enumerate() {
        let body = body.replace('@', change[version]);
        source.push_str(&match signature.strip_prefix("free ") {
            Some(signature) => {
                format!("pub fn owner_{index}{signature} {{\n    {body}\n}}\n\n")
            }
            None => format!(
                "impl C {{\n    pub fn owner_{index}{signature} {{\n        {body}\n    }}\n}}\n\n"
            ),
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
fn a_write_both_versions_agree_on_is_not_credited() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-written-20986-{}", std::process::id()));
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
    for (index, (reading, signature, .., test)) in ROWS.iter().enumerate() {
        let owner = format!("owner_{index}");
        let gap_owner = if signature.starts_with("free ") {
            owner.clone()
        } else {
            format!("impl C::{owner}")
        };
        let of = |families: &[&str]| -> Vec<&str> {
            findings
                .iter()
                .filter(|finding| {
                    let text = |path: &str| finding.pointer(path).and_then(Value::as_str);
                    text("/probe/family").is_some_and(|family| families.contains(&family))
                        && text("/canonical_gap/owner") == Some(gap_owner.as_str())
                })
                .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
                .collect()
        };
        let classes = of(&["field_construction", "side_effect"]);
        // Each test notices the whole call gone, whatever it writes.
        let deleted = of(&["call_deletion"]);
        if deleted.iter().any(|class| *class != "exposed") {
            wrong.push(format!(
                "{owner} {test}: the call deleted reads {deleted:?}"
            ));
        }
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
