//! #20423: an arithmetic edit the asserted receiver's value hides. The owner
//! returns `self.0 / 2`, edited to `self.0 / 4`, and at a receiver holding 0
//! both versions return 0. The receiver is a local, `Type::default()`,
//! `Type::from(0)`, or built by a constructor from a local or past a guard.
//!
//! `rustc --test` ran every row on both versions when the table was written:
//! the `Agree` tests pass on both, the `Differ` tests fail after the edit.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// Both versions give the asserted value.
    Agree,
    /// The assertion tells the versions apart.
    Differ,
}
use Reading::{Agree, Differ};

const TUPLE: &str = "#[derive(Debug, Clone, Copy, Default)]\npub struct T(pub u64);";
const PLAIN: &str = "#[derive(Debug, Clone, Copy)]\npub struct T(pub u64);";
const RECORD: &str = "#[derive(Debug, Clone, Copy)]\npub struct T {\n    pub size: u64,\n}";

/// The declaration of the owner's type `T`, its other impls, and the test.
type Row = (Reading, &'static str, &'static str, &'static str);

const ROWS: &[Row] = &[
    (Agree, TUPLE, "", "let z = T(0); assert_eq!(z.part(), 0);"),
    (Differ, TUPLE, "", "let z = T(4); assert_eq!(z.part(), 2);"),
    (
        Agree,
        TUPLE,
        "",
        "let z = T(0); let got = z.part(); assert_eq!(got, 0);",
    ),
    (
        Agree,
        RECORD,
        "",
        "let z = T { size: 0 }; assert_eq!(z.part(), 0);",
    ),
    (
        Differ,
        RECORD,
        "",
        "let z = T { size: 4 }; assert_eq!(z.part(), 2);",
    ),
    (Agree, TUPLE, "", "assert_eq!(T::default().part(), 0);"),
    (
        Agree,
        TUPLE,
        "",
        "let z = T::default(); assert_eq!(z.part(), 0);",
    ),
    (
        Agree,
        PLAIN,
        "impl Default for T {\n    fn default() -> Self {\n        Self(1)\n    }\n}",
        "assert_eq!(T::default().part(), 0);",
    ),
    (
        Differ,
        PLAIN,
        "impl Default for T {\n    fn default() -> Self {\n        Self(4)\n    }\n}",
        "assert_eq!(T::default().part(), 2);",
    ),
    (
        Agree,
        TUPLE,
        "impl From<u64> for T {\n    fn from(n: u64) -> Self {\n        Self(n)\n    }\n}",
        "assert_eq!(T::from(0).part(), 0);",
    ),
    (
        Differ,
        TUPLE,
        "impl From<u64> for T {\n    fn from(n: u64) -> Self {\n        Self(n)\n    }\n}",
        "assert_eq!(T::from(4).part(), 2);",
    ),
    (
        Agree,
        TUPLE,
        "impl From<u64> for T {\n    fn from(n: u64) -> Self {\n        Self(n)\n    }\n}",
        "let z: T = 0.into(); assert_eq!(z.part(), 0);",
    ),
    (
        Differ,
        TUPLE,
        "impl From<u64> for T {\n    fn from(n: u64) -> Self {\n        Self(n)\n    }\n}",
        "let z: T = 4.into(); assert_eq!(z.part(), 2);",
    ),
    (
        Differ,
        TUPLE,
        "impl From<u8> for T {\n    fn from(n: u8) -> Self {\n        Self(n as u64)\n    }\n}\nimpl From<u64> for T {\n    fn from(n: u64) -> Self {\n        Self(n + 4)\n    }\n}",
        "assert_eq!(T::from(0u64).part(), 2);",
    ),
    (
        Agree,
        TUPLE,
        "impl T {\n    pub fn b(n: u64) -> Self {\n        Self(n)\n    }\n}",
        "let n = 0; assert_eq!(T::b(n).part(), 0);",
    ),
    (
        Differ,
        TUPLE,
        "impl T {\n    pub fn b(n: u64) -> Self {\n        Self(n)\n    }\n}",
        "let n = 4; assert_eq!(T::b(n).part(), 2);",
    ),
    (
        Agree,
        TUPLE,
        "impl T {\n    pub fn b(n: u64) -> Self {\n        Self(n)\n    }\n}",
        "let n = 0; let z = T::b(n); assert_eq!(z.part(), 0);",
    ),
    (
        Agree,
        TUPLE,
        "",
        "let mut z = T(9); z.0 = 0; assert_eq!(z.part(), 0);",
    ),
    (
        Differ,
        TUPLE,
        "",
        "let mut z = T(0); z.0 = 4; assert_eq!(z.part(), 2);",
    ),
    (
        Differ,
        TUPLE,
        "",
        "let mut z = T(0); assert_eq!(z.part(), 0); z.0 = 4; assert_eq!(z.part(), 2);",
    ),
    (
        Differ,
        TUPLE,
        "impl T {\n    pub fn grow(&mut self) {\n        self.0 += 4;\n    }\n}",
        "let mut z = T(0); z.grow(); assert_eq!(z.part(), 2);",
    ),
    (
        Differ,
        TUPLE,
        "",
        "let z = T(0); let z = T(z.0 + 4); assert_eq!(z.part(), 2);",
    ),
    (
        Agree,
        TUPLE,
        "impl T {\n    pub fn b(n: u64) -> Self {\n        if n > 100 {\n            return Self(100);\n        }\n        Self(n)\n    }\n}",
        "assert_eq!(T::b(0).part(), 0);",
    ),
    (
        Differ,
        TUPLE,
        "impl T {\n    pub fn b(n: u64) -> Self {\n        if n > 100 {\n            return Self(100);\n        }\n        Self(n)\n    }\n}",
        "assert_eq!(T::b(4).part(), 2);",
    ),
    (
        Differ,
        TUPLE,
        "impl T {\n    pub fn b(n: u64) -> Self {\n        if n > 100 {\n            return Self(100);\n        }\n        Self(n)\n    }\n}",
        "assert_eq!(T::b(500).part(), 50);",
    ),
    (
        Agree,
        TUPLE,
        "impl T {\n    pub fn b(n: u64) -> Self {\n        if n < 10 {\n            return Self(0);\n        }\n        Self(n)\n    }\n}",
        "assert_eq!(T::b(4).part(), 0);",
    ),
    (
        Differ,
        TUPLE,
        "impl T {\n    pub fn b(n: u64) -> Self {\n        if small(n) {\n            return Self(4);\n        }\n        Self(n)\n    }\n}",
        "assert_eq!(T::b(0).part(), 2);",
    ),
];

/// The library with every owner dividing by `divisor`. Each row has its own
/// type and method name.
fn library(divisor: u32) -> String {
    let named = |text: &str, index: usize| {
        text.replace("part(", &format!("part_{index}("))
            .replace("T(", &format!("Size{index}("))
            .replace("T {", &format!("Size{index} {{"))
            .replace("T::", &format!("Size{index}::"))
            .replace(": T ", &format!(": Size{index} "))
    };
    let mut source = String::from("pub fn small(n: u64) -> bool {\n    n < 10\n}\n\n");
    for (index, (_, declaration, items, _)) in ROWS.iter().enumerate() {
        let field = if *declaration == RECORD { "size" } else { "0" };
        source.push_str(&named(
            &format!(
                "{declaration}\n\n{items}\n\nimpl T {{\n    pub fn part(&self) -> u64 {{\n        self.{field} / {divisor}\n    }}\n}}\n\n"
            ),
            index,
        ));
    }
    source.push_str("#[cfg(test)]\nmod tests {\n    use super::*;\n\n");
    for (index, (.., test)) in ROWS.iter().enumerate() {
        let test = named(test, index).replace("; ", ";\n        ");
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
fn a_receiver_value_both_versions_answer_alike_is_not_credited() -> Result<(), String> {
    let root =
        std::env::temp_dir().join(format!("ripr-receiver-value-20423-{}", std::process::id()));
    let (before, after) = (library(2), library(4));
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
        let owner = format!("part_{index}");
        let classes: Vec<&str> = findings
            .iter()
            .filter(|finding| {
                let text = |path: &str| finding.pointer(path).and_then(Value::as_str);
                text("/probe/family") == Some("return_value")
                    && text("/canonical_gap/owner")
                        .is_some_and(|name| name.rsplit("::").next() == Some(owner.as_str()))
            })
            .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
            .collect();
        let expected = match reading {
            Agree => "weakly_exposed",
            Differ => "exposed",
        };
        if classes != [expected] {
            wrong.push(format!("{owner} {test}: {classes:?}, expected {expected}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
