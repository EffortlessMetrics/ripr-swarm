//! #20934: a changed struct field read `exposed` from an assertion whose input
//! gives the field one value on both versions (`minor * 2` changed to
//! `minor + 2`, asserted at 2). The test passes on both, so it observes nothing
//! of the change. An input that separates the versions keeps its credit.
//!
//! Each row is one owner and one test. `cargo test` ran every row on both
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

/// The owner's return type, its body with `@` for the changed expression, that
/// expression before and after, and the test statements with `F` for the
/// owner's name.
type Row = (
    Reading,
    &'static str,
    &'static str,
    [&'static str; 2],
    &'static str,
);

const VERSION: &str = "Version {\n        major,\n        minor: @,\n        patch: 3,\n    }";
const DOUBLED: [&str; 2] = ["minor * 2", "minor + 2"];

const ROWS: &[Row] = &[
    (
        Alike,
        "Version",
        VERSION,
        DOUBLED,
        "assert_eq!(F(1, 2), Version { major: 1, minor: 4, patch: 3 });",
    ),
    (
        Alike,
        "Version",
        VERSION,
        DOUBLED,
        "let v = F(1, 2);\n        assert_eq!(v, Version { major: 1, minor: 4, patch: 3 });",
    ),
    (
        Alike,
        "Version",
        VERSION,
        DOUBLED,
        "assert_eq!(F(1, 2).minor, 4);",
    ),
    (
        Alike,
        "Version",
        VERSION,
        DOUBLED,
        "let v = F(1, 2);\n        assert_eq!((v.major, v.minor), (1, 4));",
    ),
    (
        Alike,
        "Version",
        "let k = minor + 1;\n    Version {\n        major,\n        minor: @,\n        patch: 3,\n    }",
        ["k * 2", "k + 2"],
        "assert_eq!(F(1, 1), Version { major: 1, minor: 4, patch: 3 });",
    ),
    (
        Alike,
        "Version",
        "if major == 0 {\n        return Version { major: 9, minor: 9, patch: 9 };\n    }\n    Version {\n        major,\n        minor: @,\n        patch: 3,\n    }",
        DOUBLED,
        "assert_eq!(F(1, 2), Version { major: 1, minor: 4, patch: 3 });",
    ),
    (
        Alike,
        "Option<Version>",
        "Some(Version {\n        major,\n        minor: @,\n        patch: 3,\n    })",
        DOUBLED,
        "assert_eq!(F(1, 2), Some(Version { major: 1, minor: 4, patch: 3 }));",
    ),
    (
        Alike,
        "Tagged",
        "Tagged {\n        tag: \"v\",\n        version: Version { major, minor: @, patch: 3 },\n    }",
        DOUBLED,
        "assert_eq!(F(1, 2).version, Version { major: 1, minor: 4, patch: 3 });",
    ),
    (
        Apart,
        "Version",
        VERSION,
        DOUBLED,
        "assert_eq!(F(1, 5), Version { major: 1, minor: 7, patch: 3 });",
    ),
    (
        Apart,
        "Version",
        VERSION,
        DOUBLED,
        "assert_eq!(F(1, 5).minor, 7);",
    ),
    (
        Apart,
        "Version",
        VERSION,
        DOUBLED,
        "let v = F(1, 5);\n        assert_eq!((v.major, v.minor), (1, 7));",
    ),
    (
        Apart,
        "Version",
        VERSION,
        DOUBLED,
        "assert_eq!(F(1, 2), Version { major: 1, minor: 4, patch: 3 });\n        assert_eq!(F(1, 5), Version { major: 1, minor: 7, patch: 3 });",
    ),
    (
        Apart,
        "Version",
        "let k = minor + 1;\n    Version {\n        major,\n        minor: @,\n        patch: 3,\n    }",
        ["k * 2", "k + 2"],
        "assert_eq!(F(1, 4), Version { major: 1, minor: 7, patch: 3 });",
    ),
    (
        Apart,
        "Option<Version>",
        "Some(Version {\n        major,\n        minor: @,\n        patch: 3,\n    })",
        DOUBLED,
        "assert_eq!(F(1, 5), Some(Version { major: 1, minor: 7, patch: 3 }));",
    ),
    // A helper's result is not read, so the reading stays as it was.
    (
        Apart,
        "Version",
        VERSION,
        ["half(minor)", "minor + 2"],
        "assert_eq!(F(1, 5), Version { major: 1, minor: 7, patch: 3 });",
    ),
    // Nor is a helper that builds another field.
    (
        Apart,
        "Version",
        "Version {\n        major,\n        minor: @,\n        patch: base().patch,\n    }",
        DOUBLED,
        "assert_eq!(F(1, 5), Version { major: 1, minor: 7, patch: 3 });",
    ),
];

const TYPES: &str = "#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tagged {
    pub tag: &'static str,
    pub version: Version,
}

pub fn half(n: u64) -> u64 {
    n / 2
}

pub fn base() -> Version {
    Version { major: 1, minor: 0, patch: 3 }
}

";

fn library(version: usize) -> String {
    let mut source = String::from(TYPES);
    for (index, (_, returned, body, change, _)) in ROWS.iter().enumerate() {
        let body = body.replace('@', change[version]);
        source.push_str(&format!(
            "pub fn owner_{index}(major: u64, minor: u64) -> {returned} {{\n    {body}\n}}\n\n"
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
fn a_field_with_one_value_on_both_versions_is_not_credited() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-struct-field-20934-{}", std::process::id()));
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
                text("/probe/family") == Some("field_construction")
                    && text("/canonical_gap/owner") == Some(owner.as_str())
            })
            .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
            .collect();
        let expected = match reading {
            Alike => "weakly_exposed",
            Apart => "exposed",
        };
        if classes != [expected] {
            wrong.push(format!("{owner} {test}: {classes:?}, expected {expected}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
