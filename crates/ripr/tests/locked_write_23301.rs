//! #23301: a changed write to a value behind a `Mutex` read `exposed`
//! from a test whose input leaves the same value on both versions
//! (`*self.t.lock().unwrap() = n * 2;` changed to `n + 2`, run on 2).
//! An input that separates the versions keeps its credit, and so does a value
//! that may be reached by another name.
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

/// The owner's parameters and return type (`free` for one outside `impl B`),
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
        "(&self, n: i64)",
        "*self.t.lock().unwrap() = @;",
        ["n * 2", "n + 2"],
        "let b = B::new(5);\n        b.F(2);\n        assert_eq!(*b.t.lock().unwrap(), 4);",
    ),
    (
        Apart,
        "(&self, n: i64)",
        "*self.t.lock().unwrap() = @;",
        ["n * 2", "n + 2"],
        "let b = B::new(5);\n        b.F(3);\n        assert_eq!(*b.t.lock().unwrap(), 5);",
    ),
    (
        Alike,
        "(&mut self, n: i64)",
        "*self.t.lock().unwrap() = @;",
        ["n * 2", "n + 2"],
        "let mut b = B::new(5);\n        b.F(2);\n        assert_eq!(*b.t.lock().unwrap(), 4);",
    ),
    (
        Apart,
        "(&mut self, n: i64)",
        "*self.t.lock().unwrap() = @;",
        ["n * 2", "n + 2"],
        "let mut b = B::new(5);\n        b.F(3);\n        assert_eq!(*b.t.lock().unwrap(), 5);",
    ),
    (
        Alike,
        "(&self, n: i64)",
        "@;",
        [
            "*self.t.lock().unwrap() += n",
            "*self.t.lock().unwrap() -= n",
        ],
        "let b = B::new(7);\n        b.F(0);\n        assert_eq!(*b.t.lock().unwrap(), 7);",
    ),
    (
        Apart,
        "(&self, n: i64)",
        "@;",
        [
            "*self.t.lock().unwrap() += n",
            "*self.t.lock().unwrap() -= n",
        ],
        "let b = B::new(7);\n        b.F(1);\n        assert_eq!(*b.t.lock().unwrap(), 6);",
    ),
    (
        Alike,
        "(&self, n: i64)",
        "@;",
        [
            "*self.t.lock().expect(\"lock\") += n",
            "*self.t.lock().expect(\"lock\") -= n",
        ],
        "let b = B::new(7);\n        b.F(0);\n        assert_eq!(*b.t.lock().unwrap(), 7);",
    ),
    (
        Apart,
        "(&self, n: i64)",
        "@;",
        [
            "*self.t.lock().expect(\"lock\") += n",
            "*self.t.lock().expect(\"lock\") -= n",
        ],
        "let b = B::new(7);\n        b.F(1);\n        assert_eq!(*b.t.lock().unwrap(), 6);",
    ),
    (
        Alike,
        "(&self, n: i64)",
        "*self.t.lock().unwrap_or_else(|held| held.into_inner()) = @;",
        ["n * 2", "n + 2"],
        "let b = B::new(5);\n        b.F(2);\n        assert_eq!(*b.t.lock().unwrap(), 4);",
    ),
    (
        Apart,
        "(&self, n: i64)",
        "*self.t.lock().unwrap_or_else(|held| held.into_inner()) = @;",
        ["n * 2", "n + 2"],
        "let b = B::new(5);\n        b.F(3);\n        assert_eq!(*b.t.lock().unwrap(), 5);",
    ),
    (
        Alike,
        "(&self, n: i64)",
        "self.v.lock().unwrap().push(@);",
        ["n * 2", "n + 2"],
        "let b = B::new(5);\n        b.F(2);\n        assert_eq!(*b.v.lock().unwrap(), vec![4]);",
    ),
    (
        Apart,
        "(&self, n: i64)",
        "self.v.lock().unwrap().push(@);",
        ["n * 2", "n + 2"],
        "let b = B::new(5);\n        b.F(3);\n        assert_eq!(*b.v.lock().unwrap(), vec![5]);",
    ),
    (
        Alike,
        "(&self, n: i64)",
        "{\n            let mut held = self.t.lock().unwrap();\n            *held += 1;\n        }\n        *self.t.lock().unwrap() += @;",
        ["n * 2", "n + 2"],
        "let b = B::new(5);\n        b.F(2);\n        assert_eq!(*b.t.lock().unwrap(), 10);",
    ),
    (
        Apart,
        "(&self, n: i64)",
        "{\n            let mut held = self.t.lock().unwrap();\n            *held += 1;\n        }\n        *self.t.lock().unwrap() += @;",
        ["n * 2", "n + 2"],
        "let b = B::new(5);\n        b.F(3);\n        assert_eq!(*b.t.lock().unwrap(), 11);",
    ),
    (
        Alike,
        "(&self, n: i64)",
        "{\n            let mut held = self.v.lock().unwrap();\n            held.push(1);\n        }\n        self.v.lock().unwrap().push(@);",
        ["n * 2", "n + 2"],
        "let b = B::new(5);\n        b.F(2);\n        assert_eq!(*b.v.lock().unwrap(), vec![1, 4]);",
    ),
    (
        Apart,
        "(&self, n: i64)",
        "{\n            let mut held = self.v.lock().unwrap();\n            held.push(1);\n        }\n        self.v.lock().unwrap().push(@);",
        ["n * 2", "n + 2"],
        "let b = B::new(5);\n        b.F(3);\n        assert_eq!(*b.v.lock().unwrap(), vec![1, 5]);",
    ),
    (
        Alike,
        "(&self, n: i64)",
        "self.s.lock().unwrap().k = @;",
        ["n * 2", "n + 2"],
        "let b = B::new(5);\n        b.F(2);\n        assert_eq!(b.s.lock().unwrap().k, 4);",
    ),
    (
        Apart,
        "(&self, n: i64)",
        "self.s.lock().unwrap().k = @;",
        ["n * 2", "n + 2"],
        "let b = B::new(5);\n        b.F(3);\n        assert_eq!(b.s.lock().unwrap().k, 5);",
    ),
    (
        Alike,
        "free (t: &Mutex<i64>, n: i64)",
        "*t.lock().unwrap() = @;",
        ["n * 2", "n + 2"],
        "let t = Mutex::new(5);\n        F(&t, 2);\n        assert_eq!(*t.lock().unwrap(), 4);",
    ),
    (
        Apart,
        "free (t: &Mutex<i64>, n: i64)",
        "*t.lock().unwrap() = @;",
        ["n * 2", "n + 2"],
        "let t = Mutex::new(5);\n        F(&t, 3);\n        assert_eq!(*t.lock().unwrap(), 5);",
    ),
    (
        Apart,
        "free (t: &Arc<Mutex<i64>>, n: i64)",
        "let other = Arc::clone(t);\n    *other.lock().unwrap() = @;",
        ["n * 2", "n + 2"],
        "let t = Arc::new(Mutex::new(5));\n        F(&t, 3);\n        assert_eq!(*t.lock().unwrap(), 5);",
    ),
    (
        Apart,
        "free (t: &Mutex<i64>, n: i64)",
        "*t.lock().unwrap() = @;",
        ["n * 2", "n + 2"],
        "let t = Arc::new(Mutex::new(5));\n        let other = Arc::clone(&t);\n        F(&t, 3);\n        assert_eq!(*other.lock().unwrap(), 5);",
    ),
    (
        Apart,
        "free (t: &Mutex<i64>, n: i64)",
        "*t.lock().unwrap() = @;",
        ["n * 2", "n + 2"],
        "let t = Arc::new(Mutex::new(5));\n        let other = t.clone();\n        F(&t, 3);\n        assert_eq!(*other.lock().unwrap(), 5);",
    ),
    (
        Apart,
        "free (t: &Mutex<i64>, n: i64)",
        "let other = t;\n    *other.lock().unwrap() = @;",
        ["n * 2", "n + 2"],
        "let t = Mutex::new(5);\n        F(&t, 3);\n        assert_eq!(*t.lock().unwrap(), 5);",
    ),
];

const TYPES: &str = "use std::sync::{Arc, Mutex};

pub struct B {
    pub t: Mutex<i64>,
    pub v: Mutex<Vec<i64>>,
    pub s: Mutex<S>,
}

pub struct S {
    pub k: i64,
}

impl B {
    pub fn new(n: i64) -> B {
        B { t: Mutex::new(n), v: Mutex::new(Vec::new()), s: Mutex::new(S { k: n }) }
    }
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
                "impl B {{\n    pub fn owner_{index}{signature} {{\n        {body}\n    }}\n}}\n\n"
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
fn a_locked_write_both_versions_agree_on_is_not_credited() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-locked-23301-{}", std::process::id()));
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
            format!("impl B::{owner}")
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
        // An assignment through a lock has one finding, under its `lock()`.
        let mut classes = of(&["field_construction", "side_effect"]);
        let deleted = of(&["call_deletion"]);
        if classes.is_empty() {
            classes = deleted;
        } else if deleted.iter().any(|class| *class != "exposed") {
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
