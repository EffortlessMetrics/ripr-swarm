//! #21263: a call added inside a `let` that only sets a limit read `exposed`
//! from any test that compares a whole struct. `let max = n.saturating_mul(64)`
//! over several lines, read by `if n > max`, gives a returned struct that is
//! the same with and without the call for every small `n`. A call whose value
//! reaches the struct, or a test that sees the comparison turn the other way
//! without the call, keeps its credit.
//!
//! Each row is one function and one test. `cargo test` ran every row with and
//! without the call when the table was written: the `Alike` tests pass both
//! times and the `Apart` tests fail without it.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// The test passes with and without the call.
    Alike,
    /// The test fails without the call.
    Apart,
}
use Reading::{Alike, Apart};

/// The added call, the owner's body with `@` for the line it is on, and the
/// test's statements with `F` for the owner's name.
type Row = (Reading, &'static str, &'static str, &'static str);

const ROWS: &[Row] = &[
    (
        Alike,
        ".saturating_add(5)",
        "    let max = n\n        @\n        .min(9000);\n    if n > max {\n        return S { a: 0, b: 0 };\n    }\n    S { a: n, b: 1 }",
        "assert_eq!(F(3), S { a: 3, b: 1 });",
    ),
    (
        Alike,
        ".saturating_mul(2)",
        "    let max = n\n        @\n        .min(9000);\n    if n > 5 && n > max {\n        return S { a: 0, b: 0 };\n    }\n    S { a: n, b: 1 }",
        "assert_eq!(F(3), S { a: 3, b: 1 });",
    ),
    (
        Alike,
        ".saturating_mul(2)",
        "    let max = n\n        @\n        .min(9000);\n    if n == 0 {\n        return S { a: 1, b: 0 };\n    } else if n > max {\n        return S { a: 0, b: 0 };\n    }\n    S { a: n, b: 1 }",
        "assert_eq!(F(3), S { a: 3, b: 1 });",
    ),
    (
        Alike,
        ".saturating_add(5)",
        "    let max = n\n        @\n        .min(9000);\n    let mut o = Vec::with_capacity(max as usize);\n    o.push(n);\n    S { a: o[0], b: 1 }",
        "assert_eq!(F(3), S { a: 3, b: 1 });",
    ),
    (
        Alike,
        ".max(1)",
        "    let max = n\n        @\n        .min(9000);\n    if n > max {\n        return S { a: 0, b: 0 };\n    }\n    let list = vec![n];\n    S { a: list[0], b: 1 }",
        "assert_eq!(F(3), S { a: 3, b: 1 });",
    ),
    (
        Apart,
        ".saturating_add(5)",
        "    let max = n\n        @\n        .min(9000);\n    if n >= max {\n        return S { a: 0, b: 0 };\n    }\n    S { a: n, b: 1 }",
        "assert_eq!(F(3), S { a: 3, b: 1 });",
    ),
    (
        Apart,
        ".min(100)",
        "    let max = n\n        @\n        .min(9000);\n    if n > max {\n        return S { a: 0, b: 0 };\n    }\n    S { a: n, b: 1 }",
        "assert_eq!(F(500), S { a: 0, b: 0 });",
    ),
    (
        Apart,
        ".saturating_add(5)",
        "    let max = n\n        @\n        .min(9000);\n    S { a: max, b: 1 }",
        "assert_eq!(F(3), S { a: 8, b: 1 });",
    ),
    (
        Apart,
        ".saturating_add(5)",
        "    let max = n\n        @\n        .min(9000);\n    if n > max {\n        return S { a: 0, b: 0 };\n    }\n    S { a: max, b: 1 }",
        "assert_eq!(F(3), S { a: 8, b: 1 });",
    ),
    (
        Apart,
        ".saturating_add(5)",
        "    let max = n\n        @\n        .min(9000);\n    let big = max > 6;\n    S { a: big as u32, b: 1 }",
        "assert_eq!(F(3), S { a: 1, b: 1 });",
    ),
    (
        Alike,
        "list.reserve(9);",
        "    let mut list = vec![n];\n    @\n    S { a: list[0], b: 1 }",
        "assert_eq!(F(3), S { a: 3, b: 1 });",
    ),
    (
        Alike,
        "list.shrink_to_fit();",
        "    let mut list = Vec::with_capacity(9);\n    list.push(n);\n    @\n    S { a: list[0], b: 1 }",
        "assert_eq!(F(3), S { a: 3, b: 1 });",
    ),
    (
        Apart,
        ".saturating_mul(4)",
        "    let list = vec![n; 2];\n    let max = list\n        .len()\n        @\n        .min(9000);\n    if list.len() + 1 > max {\n        return S { a: 0, b: 0 };\n    }\n    S { a: list[0], b: 1 }",
        "assert_eq!(F(3), S { a: 3, b: 1 });",
    ),
    (
        Apart,
        ".saturating_mul(4)",
        "    let max = n\n        @\n        .min(9000);\n    let mut sum = 0;\n    for step in 0..=n {\n        sum += step;\n        if sum > max {\n            return S { a: 0, b: 0 };\n        }\n    }\n    S { a: sum, b: 1 }",
        "assert_eq!(F(3), S { a: 6, b: 1 });",
    ),
    (
        Apart,
        "list.reverse();",
        "    let mut list = vec![n, 1];\n    @\n    S { a: list[0], b: 1 }",
        "assert_eq!(F(3), S { a: 1, b: 1 });",
    ),
    (
        Apart,
        "seats.reserve(n);",
        "    let mut seats = Seats { left: 9 };\n    @\n    S { a: seats.left, b: 1 }",
        "assert_eq!(F(3), S { a: 6, b: 1 });",
    ),
    // A result taken out by a pattern: no reader follows it to the call.
    (
        Apart,
        ".saturating_mul(4)",
        "    let max = n\n        @\n        .min(9000);\n    if n + 1 > max {\n        return S { a: 0, b: 0 };\n    }\n    S { a: n, b: 1 }",
        "let Some(got) = Some(F(3)) else { panic!(\"none\") };\n        assert_eq!(got, S { a: 3, b: 1 });",
    ),
    (
        Apart,
        ".saturating_mul(4)",
        "    let max = n\n        @\n        .min(9000);\n    if n + 1 > max {\n        return S { a: 0, b: 0 };\n    }\n    S { a: n, b: 1 }",
        "let Some(got) = Some(F(3)) else { unreachable!() };\n        assert_eq!(got, S { a: 3, b: 1 });",
    ),
    (
        Apart,
        ".saturating_mul(4)",
        "    let max = n\n        @\n        .min(9000);\n    if n + 1 > max {\n        return S { a: 0, b: 0 };\n    }\n    S { a: n, b: 1 }",
        "let got = match Some(F(3)) { Some(got) => got, None => panic!() };\n        assert_eq!(got, S { a: 3, b: 1 });",
    ),
    (
        Apart,
        ".saturating_mul(4)",
        "    let max = n\n        @\n        .min(9000);\n    if n + 1 > max {\n        return S { a: 0, b: 0 };\n    }\n    S { a: n, b: 1 }",
        "let read = Some(F(3));\n        let Some(got) = read else { panic!(\"none\") };\n        assert_eq!(got, S { a: 3, b: 1 });",
    ),
    (
        Apart,
        ".saturating_mul(4)",
        "    let max = n\n        @\n        .min(9000);\n    if n + 1 > max {\n        return S { a: 0, b: 0 };\n    }\n    S { a: n, b: 1 }",
        "for got in [F(3)] {\n            assert_eq!(got, S { a: 3, b: 1 });\n        }",
    ),
];

const TYPES: &str = "#[derive(Clone, Debug, PartialEq)]
pub struct S {
    pub a: u32,
    pub b: u32,
}

struct Seats {
    left: u32,
}

impl Seats {
    fn reserve(&mut self, seats: u32) {
        self.left -= seats;
    }
}

";

/// Version 0 leaves out the line version 1 adds.
fn library(version: usize) -> String {
    let mut source = String::from(TYPES);
    for (index, (_, call, body, _)) in ROWS.iter().enumerate() {
        source.push_str(&format!("pub fn owner_{index}(n: u32) -> S {{\n"));
        for line in body.lines() {
            if line.trim() != "@" {
                source.push_str(&format!("{line}\n"));
            } else if version == 1 {
                source.push_str(&format!("{}\n", line.replace('@', call)));
            }
        }
        source.push_str("}\n\n");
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

/// A unified diff from `before` to `after`, and the lines it adds.
fn patch(before: &str, after: &str) -> (String, Vec<usize>) {
    let mut patch =
        String::from("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n");
    let mut added = Vec::new();
    let mut old = before.lines().peekable();
    for (at, new) in after.lines().enumerate() {
        if old.next_if_eq(&new).is_none() {
            let line = at + 1;
            let above = at - added.len();
            patch.push_str(&format!("@@ -{above},0 +{line} @@\n+{new}\n"));
            added.push(line);
        }
    }
    (patch, added)
}

#[test]
fn a_call_that_only_sets_a_limit_is_not_credited_by_a_struct() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-limit-21263-{}", std::process::id()));
    let (before, after) = (library(0), library(1));
    let (patch, changed) = patch(&before, &after);
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write(&root.join("src/lib.rs"), &after)?;
    write(&root.join("change.patch"), &patch)?;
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
    assert_eq!(changed.len(), ROWS.len(), "one added line in each row");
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
                        .is_some_and(|family| family == "call_deletion")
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
