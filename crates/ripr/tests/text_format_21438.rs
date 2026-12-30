//! #21438: a returned text changes its letter case or the padding of a
//! placeholder, and the tested input prints the same text either way:
//! `format!("{:03}", n)` changed to `format!("{:02}", n)` beside
//! `assert_eq!(f(123), "123")`. ripr did not read a placeholder's width, fill or
//! precision, so the test kept `exposed`. An input that prints two texts keeps
//! its credit, and so does a specification that is not read (`{n:+}`, `{n:x}`).
//!
//! Each row is one function and one test. `cargo test` ran every row on both
//! versions when the table was written: the `Alike` tests pass on both and the
//! `Apart` tests fail on the old one.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// The tested input prints one text on both versions.
    Alike,
    /// The assertion tells the versions apart.
    Apart,
}
use Reading::{Alike, Apart};

/// The owner's parameters and return type, its returned expression before and
/// after, the test's argument and the text it expects.
type Row = (
    Reading,
    &'static str,
    [&'static str; 2],
    &'static str,
    &'static str,
);

const ROWS: &[Row] = &[
    (
        Alike,
        "(s: &str) -> String",
        ["s.trim().to_lowercase()", "s.trim().to_uppercase()"],
        "\" 123 \"",
        "\"123\"",
    ),
    (
        Apart,
        "(s: &str) -> String",
        ["s.trim().to_lowercase()", "s.trim().to_uppercase()"],
        "\"Ab\"",
        "\"AB\"",
    ),
    (
        Alike,
        "(n: i64) -> String",
        ["format!(\"{:03}\", n)", "format!(\"{:02}\", n)"],
        "123",
        "\"123\"",
    ),
    (
        Apart,
        "(n: i64) -> String",
        ["format!(\"{:03}\", n)", "format!(\"{:02}\", n)"],
        "7",
        "\"07\"",
    ),
    (
        Alike,
        "(n: i64) -> String",
        ["format!(\"{:03}\", n)", "format!(\"{:02}\", n)"],
        "-12",
        "\"-12\"",
    ),
    (
        Apart,
        "(n: i64) -> String",
        ["format!(\"{:04}\", n)", "format!(\"{:4}\", n)"],
        "-12",
        "\" -12\"",
    ),
    (
        Apart,
        "(n: i64) -> String",
        ["format!(\"#{n:<4}\")", "format!(\"#{n:4}\")"],
        "12",
        "\"#  12\"",
    ),
    (
        Apart,
        "(s: &str) -> String",
        ["format!(\"{s:>5}|\")", "format!(\"{s:5}|\")"],
        "\"ab\"",
        "\"ab   |\"",
    ),
    (
        Alike,
        "(s: &str) -> String",
        ["format!(\"{s:-^6}\")", "format!(\"{s:-<6}\")"],
        "\"abcdef\"",
        "\"abcdef\"",
    ),
    (
        Apart,
        "(s: &str) -> String",
        ["format!(\"{s:-^6}\")", "format!(\"{s:-<6}\")"],
        "\"ab\"",
        "\"ab----\"",
    ),
    (
        Alike,
        "(s: &str) -> String",
        ["format!(\"{s:.3}\")", "format!(\"{s:.4}\")"],
        "\"abc\"",
        "\"abc\"",
    ),
    (
        Apart,
        "(s: &str) -> String",
        ["format!(\"{s:.3}\")", "format!(\"{s:.4}\")"],
        "\"abcd\"",
        "\"abcd\"",
    ),
    (
        Apart,
        "(s: &str) -> String",
        ["format!(\"{s:?}\")", "format!(\"{s}\")"],
        "\"a\"",
        "\"a\"",
    ),
    (
        Apart,
        "(n: i64) -> String",
        ["format!(\"{n:+}\")", "format!(\"{n}\")"],
        "5",
        "\"5\"",
    ),
    (
        Apart,
        "(n: i64) -> String",
        ["format!(\"{n:x}\")", "format!(\"{n}\")"],
        "12",
        "\"12\"",
    ),
];

fn library(version: usize) -> String {
    let mut source = String::new();
    for (index, (_, signature, change, ..)) in ROWS.iter().enumerate() {
        source.push_str(&format!(
            "pub fn owner_{index}{signature} {{\n    {}\n}}\n\n",
            change[version]
        ));
    }
    source.push_str("#[cfg(test)]\nmod tests {\n    use super::*;\n\n");
    for (index, (.., argument, expected)) in ROWS.iter().enumerate() {
        source.push_str(&format!(
            "    #[test]\n    fn row_{index}() {{\n        assert_eq!(owner_{index}({argument}), {expected});\n    }}\n\n"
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
fn a_text_printed_alike_on_both_versions_is_not_credited() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-text-format-21438-{}", std::process::id()));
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
    for (index, (reading, _, [old, new], argument, _)) in ROWS.iter().enumerate() {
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
            wrong.push(format!(
                "{old} to {new} at {argument}: {classes:?}, expected {expected}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
