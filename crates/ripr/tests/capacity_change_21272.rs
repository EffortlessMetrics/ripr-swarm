//! #21272: `Vec::with_capacity(n)` changed to `Vec::with_capacity(n + 1)` read
//! `exposed` from an equality on the returned vector, which is the same on both
//! versions. A change of the contents, a capacity that panics for the tested
//! input and a test that reads `.capacity()` keep their credit.
//!
//! Each row is one function and one test. `cargo test` ran every row on both
//! versions when the table was written: the `Alike` tests pass on both and the
//! `Apart` tests fail on one of
//! them.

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

/// The owner's parameters and return type, its body with `@` for the changed
/// expression, that expression on both versions, and the test's statements with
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
        "(n: usize) -> Vec<u8>",
        "@",
        ["Vec::with_capacity(n)", "Vec::with_capacity(n + 1)"],
        "assert_eq!(F(4), Vec::<u8>::new());",
    ),
    (
        Alike,
        "(n: usize) -> Vec<u8>",
        "@",
        ["Vec::with_capacity(n)", "Vec::with_capacity(n.max(16) * 2)"],
        "assert_eq!(F(4), Vec::<u8>::new());",
    ),
    (
        Alike,
        "(n: usize) -> String",
        "@",
        ["String::with_capacity(n)", "String::with_capacity(n + 1)"],
        "assert_eq!(F(4), String::new());",
    ),
    (
        Alike,
        "(n: usize) -> S",
        "S {\n        a: 1,\n        @,\n    }",
        [
            "list: Vec::with_capacity(n)",
            "list: Vec::with_capacity(n + 1)",
        ],
        "assert_eq!(F(4), S { a: 1, list: vec![] });",
    ),
    (
        Apart,
        "(n: usize) -> Vec<u8>",
        "@",
        ["Vec::with_capacity(n)", "Vec::with_capacity(n - 1)"],
        "assert_eq!(F(0), Vec::<u8>::new());",
    ),
    (
        Apart,
        "(n: usize) -> Vec<usize>",
        "@",
        ["Vec::with_capacity(n)", "[n + 1].to_vec()"],
        "assert_eq!(F(4), vec![5]);",
    ),
];

/// Apart from the others: a file that reads a capacity keeps its credit.
const READS_CAPACITY: &[Row] = &[(
    Apart,
    "(n: usize) -> Vec<u8>",
    "@",
    ["Vec::with_capacity(n)", "Vec::with_capacity(n + 1)"],
    "assert_eq!(F(4), Vec::<u8>::new());\n        assert_eq!(F(4).capacity(), 5);",
)];

/// A crate's own `Vec`, declared in another file, whose capacity the assertion
/// compares.
const OWN_VEC: &[Row] = &[
    (
        Apart,
        "(n: usize) -> Vec",
        "@",
        ["Vec::with_capacity(n)", "Vec::with_capacity(n + 1)"],
        "assert_eq!(F(3), 4);",
    ),
    (
        Apart,
        "(n: usize) -> ring::Vec",
        "@",
        [
            "ring::Vec::with_capacity(n)",
            "ring::Vec::with_capacity(n + 1)",
        ],
        "assert_eq!(F(3), 4);",
    ),
];

const RING: &str = "#[derive(Debug)]
pub struct Vec {
    pub cap: usize,
}

impl Vec {
    pub fn with_capacity(cap: usize) -> Vec {
        Vec { cap }
    }
}

impl PartialEq<usize> for Vec {
    fn eq(&self, other: &usize) -> bool {
        self.cap == *other
    }
}
";

const TYPES: &str = "#[derive(Clone, Debug, PartialEq)]
pub struct S {
    pub a: u8,
    pub list: Vec<u8>,
}

";

/// The first owner has a caller in `src/room.rs`, the second has none.
const CALLED_ELSEWHERE: &[Row] = &[
    (
        Apart,
        "(n: usize) -> Vec<u8>",
        "@",
        ["Vec::with_capacity(n)", "Vec::with_capacity(n + 1)"],
        "assert_eq!(F(4), Vec::<u8>::new());",
    ),
    (
        Alike,
        "(n: usize) -> Vec<u8>",
        "@",
        ["Vec::with_capacity(n)", "Vec::with_capacity(n + 1)"],
        "assert_eq!(F(4), Vec::<u8>::new());",
    ),
];

/// Its test fails on the old version, where the capacity is 20.
const ROOM: &str = "pub fn room(n: usize) -> usize {
    crate::owner_0(n).capacity()
}

#[cfg(test)]
mod tests {
    #[test]
    fn room_for_one_more() {
        assert_eq!(super::room(20), 21);
    }
}
";

fn library(types: &str, rows: &[Row], version: usize) -> String {
    let mut source = String::from(types);
    for (index, (_, signature, body, change, _)) in rows.iter().enumerate() {
        let body = body.replace('@', change[version]);
        source.push_str(&format!(
            "pub fn owner_{index}{signature} {{\n    {body}\n}}\n\n"
        ));
    }
    source.push_str("#[cfg(test)]\nmod tests {\n    use super::*;\n\n");
    for (index, (.., test)) in rows.iter().enumerate() {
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
fn a_moved_capacity_is_not_credited_by_an_equality() -> Result<(), String> {
    check("contents", TYPES, ROWS)
}

#[test]
fn a_test_that_reads_the_capacity_keeps_its_credit() -> Result<(), String> {
    check("capacity", TYPES, READS_CAPACITY)
}

#[test]
fn a_vec_of_another_module_keeps_its_credit() -> Result<(), String> {
    check("own-vec", "mod ring;\nuse ring::Vec;\n\n", OWN_VEC)?;
    // The import names no `Vec`, so the workspace's files say what it takes.
    check("glob-vec", "mod ring;\nuse ring::*;\n\n", OWN_VEC)
}

#[test]
fn a_caller_whose_capacity_is_tested_elsewhere_keeps_the_credit() -> Result<(), String> {
    check("caller", "pub mod room;\n\n", CALLED_ELSEWHERE)
}

fn check(name: &str, types: &str, rows: &[Row]) -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-{name}-21272-{}", std::process::id()));
    let (before, after) = (library(types, rows, 0), library(types, rows, 1));
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write(&root.join("src/ring.rs"), RING)?;
    if types.contains("mod room;") {
        write(&root.join("src/room.rs"), ROOM)?;
    }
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
    assert_eq!(changed.len(), rows.len(), "one changed line in each row");
    let mut wrong = Vec::new();
    for (index, ((reading, .., test), line)) in rows.iter().zip(changed).enumerate() {
        let owner = format!("owner_{index}");
        let classes: Vec<&str> = findings
            .iter()
            .filter(|finding| {
                finding.pointer("/probe/line").and_then(Value::as_u64) == Some(line as u64)
                    && finding
                        .pointer("/probe/family")
                        .and_then(Value::as_str)
                        .is_some_and(|family| {
                            matches!(family, "return_value" | "field_construction")
                        })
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
