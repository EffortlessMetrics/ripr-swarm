//! #20956: a changed return value read `exposed` from an assertion whose input
//! gives one value on both versions, when the value is built by `format!`, a
//! tuple struct, a `match` arm, a cast to a float, `sum()` or a `return`. The
//! test passes on both, so it observes nothing of the change. An input that
//! separates the versions keeps its credit.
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

/// One value for 2, another for 5.
const DOUBLED: [&str; 2] = ["n * 2", "n + 2"];

const ROWS: &[Row] = &[
    (
        Alike,
        "(n: u64) -> String",
        "format!(\"v{}\", @)",
        DOUBLED,
        "assert_eq!(F(2), \"v4\");",
    ),
    (
        Alike,
        "(n: u64) -> String",
        "format!(\"{{{n}}}: {}\", @)",
        DOUBLED,
        "assert_eq!(F(2), \"{2}: 4\");",
    ),
    (
        Alike,
        "(n: u64) -> Meters",
        "Meters(@)",
        DOUBLED,
        "assert_eq!(F(2).0, 4);",
    ),
    (
        Alike,
        "(n: u64) -> Shape",
        "Shape::Square(@)",
        DOUBLED,
        "assert_eq!(F(2), Shape::Square(4));",
    ),
    (
        Alike,
        "(n: u64) -> u64",
        "return @;",
        DOUBLED,
        "assert_eq!(F(2), 4);",
    ),
    (
        Alike,
        "(n: u64) -> u64",
        "match n {\n        0 => 0,\n        _ => @,\n    }",
        DOUBLED,
        "assert_eq!(F(2), 4);",
    ),
    (
        Alike,
        "(n: u64) -> u64",
        "match n {\n        0 => 0,\n        1 => 10,\n        _ => @,\n    }",
        ["20", "30"],
        "assert_eq!(F(1), 10);",
    ),
    (
        Alike,
        "(n: u64) -> f64",
        "(@) as f64",
        DOUBLED,
        "assert_eq!(F(2), 4.0);",
    ),
    (
        Alike,
        "(rate: f64) -> f64",
        "@",
        ["rate * 2.0", "rate + 2.0"],
        "assert_eq!(F(2.0), 4.0);",
    ),
    (
        Alike,
        "(n: u64) -> u64",
        "[@, 1].iter().sum()",
        DOUBLED,
        "assert_eq!(F(2), 5);",
    ),
    (
        Alike,
        "(n: u64) -> u64",
        "[@, 1].iter().product()",
        DOUBLED,
        "assert_eq!(F(2), 4);",
    ),
    (
        Alike,
        "(v: &[u64]) -> Vec<u64>",
        "v.iter().map(|n| @).collect()",
        DOUBLED,
        "assert_eq!(F(&[2]), vec![4]);",
    ),
    (
        Alike,
        "(v: &[u64]) -> u64",
        "v.iter().map(|n| @).sum()",
        DOUBLED,
        "assert_eq!(F(&[2]), 4);",
    ),
    (
        Alike,
        "(v: &[u64]) -> u64",
        "@",
        ["v[0] * 2", "v[0] + 2"],
        "assert_eq!(F(&[2, 9]), 4);",
    ),
    (
        Alike,
        "(n: u64) -> u64",
        "let of = Meters(n);\n    @",
        ["of.0 * 2", "of.0 + 2"],
        "assert_eq!(F(2), 4);",
    ),
    (
        Alike,
        "(n: u32) -> u64",
        "(@).into()",
        DOUBLED,
        "assert_eq!(F(2), 4);",
    ),
    (
        Alike,
        "(v: &[u64]) -> usize",
        "v.iter().filter(|n| @).count()",
        ["**n > 2", "**n >= 2"],
        "assert_eq!(F(&[1, 3]), 1);",
    ),
    (
        Alike,
        "(text: &str) -> String",
        "text.@().to_string()",
        ["trim", "trim_start"],
        "assert_eq!(F(\" a\"), \"a\");",
    ),
    (
        Alike,
        "(v: &[u64]) -> Option<u64>",
        "v.@().copied()",
        ["first", "last"],
        "assert_eq!(F(&[4]), Some(4));",
    ),
    (
        Alike,
        "(v: &[u64]) -> Vec<u64>",
        "v.iter()@.copied().collect()",
        ["", ".rev()"],
        "assert_eq!(F(&[4]), vec![4]);",
    ),
    (
        Alike,
        "(v: &[u64]) -> u64",
        "v.iter().@(1).sum::<u64>()",
        ["skip", "take"],
        "assert_eq!(F(&[4, 4]), 4);",
    ),
    (
        Alike,
        "(a: u64, b: u64) -> u64",
        "@",
        ["a.saturating_sub(b)", "a.wrapping_sub(b)"],
        "assert_eq!(F(5, 3), 2);",
    ),
    (
        Alike,
        "(line: &str) -> String",
        "format!(\"{}\\n\", @)",
        ["line.trim()", "line"],
        "assert_eq!(F(\"b\"), \"b\\n\");",
    ),
    (
        Apart,
        "(line: &str) -> String",
        "format!(\"{}\\n\", @)",
        ["line.trim()", "line"],
        "assert_eq!(F(\" b \"), \" b \\n\");",
    ),
    (
        Apart,
        "(text: &str) -> String",
        "text.@().to_string()",
        ["trim", "trim_start"],
        "assert_eq!(F(\"a \"), \"a \");",
    ),
    (
        Apart,
        "(v: &[u64]) -> Option<u64>",
        "v.@().copied()",
        ["first", "last"],
        "assert_eq!(F(&[4, 5]), Some(5));",
    ),
    (
        Apart,
        "(v: &[u64]) -> Vec<u64>",
        "v.iter()@.copied().collect()",
        ["", ".rev()"],
        "assert_eq!(F(&[4, 5]), vec![5, 4]);",
    ),
    (
        Apart,
        "(v: &[u64]) -> u64",
        "v.iter().@(1).sum::<u64>()",
        ["skip", "take"],
        "assert_eq!(F(&[4, 5]), 4);",
    ),
    (
        Apart,
        "(a: u64, b: u64) -> u64",
        "@",
        ["a.saturating_sub(b)", "a.wrapping_sub(b)"],
        "assert_eq!(F(0, 1), u64::MAX);",
    ),
    (
        Apart,
        "(v: &[u64]) -> Vec<u64>",
        "v.iter().map(|n| @).collect()",
        DOUBLED,
        "assert_eq!(F(&[2, 5]), vec![4, 7]);",
    ),
    (
        Apart,
        "(v: &[u64]) -> u64",
        "v.iter().map(|n| @).sum()",
        DOUBLED,
        "assert_eq!(F(&[5]), 7);",
    ),
    (
        Apart,
        "(v: &[u64]) -> u64",
        "@",
        ["v[0] * 2", "v[0] + 2"],
        "assert_eq!(F(&[5, 2]), 7);",
    ),
    (
        Apart,
        "(n: u64) -> u64",
        "let of = Meters(n);\n    @",
        ["of.0 * 2", "of.0 + 2"],
        "assert_eq!(F(5), 7);",
    ),
    (
        Apart,
        "(n: u32) -> u64",
        "(@).into()",
        DOUBLED,
        "assert_eq!(F(5), 7);",
    ),
    (
        Apart,
        "(v: &[u64]) -> usize",
        "v.iter().filter(|n| @).count()",
        ["**n > 2", "**n >= 2"],
        "assert_eq!(F(&[2, 3]), 2);",
    ),
    (
        Apart,
        "(n: u64) -> String",
        "format!(\"v{}\", @)",
        DOUBLED,
        "assert_eq!(F(5), \"v7\");",
    ),
    (
        Apart,
        "(n: u64) -> String",
        "format!(\"{{{n}}}: {}\", @)",
        DOUBLED,
        "assert_eq!(F(5), \"{5}: 7\");",
    ),
    (
        Apart,
        "(n: u64) -> Meters",
        "Meters(@)",
        DOUBLED,
        "assert_eq!(F(5).0, 7);",
    ),
    (
        Apart,
        "(n: u64) -> Shape",
        "Shape::Square(@)",
        DOUBLED,
        "assert_eq!(F(5), Shape::Square(7));",
    ),
    (
        Apart,
        "(n: u64) -> u64",
        "return @;",
        DOUBLED,
        "assert_eq!(F(5), 7);",
    ),
    (
        Apart,
        "(n: u64) -> u64",
        "match n {\n        0 => 0,\n        _ => @,\n    }",
        DOUBLED,
        "assert_eq!(F(5), 7);",
    ),
    (
        Apart,
        "(n: u64) -> u64",
        "match n {\n        0 => 0,\n        1 => 10,\n        _ => @,\n    }",
        ["20", "30"],
        "assert_eq!(F(7), 30);",
    ),
    (
        Apart,
        "(n: u64) -> f64",
        "(@) as f64",
        DOUBLED,
        "assert_eq!(F(5), 7.0);",
    ),
    (
        Apart,
        "(rate: f64) -> f64",
        "@",
        ["rate * 2.0", "rate + 2.0"],
        "assert_eq!(F(0.5), 2.5);",
    ),
    (
        Apart,
        "(n: u64) -> u64",
        "[@, 1].iter().sum()",
        DOUBLED,
        "assert_eq!(F(5), 8);",
    ),
    (
        Apart,
        "(n: u64) -> u64",
        "[@, 1].iter().product()",
        DOUBLED,
        "assert_eq!(F(5), 7);",
    ),
    (
        Apart,
        "(n: u64) -> u64",
        "match n {\n        0 => 0,\n        _ => @,\n    }",
        DOUBLED,
        "assert_eq!(F(2), 4);\n        assert_eq!(F(5), 7);",
    ),
    (
        Apart,
        "(n: u64) -> f64",
        "(@) as f64",
        ["n", "n * 2"],
        "assert_eq!(F(1), 2.0);",
    ),
    // A width is not read, so the reading stays as it was.
    (
        Apart,
        "(n: u64) -> String",
        "format!(\"{:>3}\", @)",
        DOUBLED,
        "assert_eq!(F(5), \"  7\");",
    ),
    (
        Apart,
        "(n: u64) -> f32",
        "(@) as f32",
        ["n", "n + 1"],
        "assert_eq!(F(2), 3.0);",
    ),
];

const TYPES: &str = "#[derive(Clone, Debug, PartialEq)]
pub struct Meters(pub u64);

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Square(u64),
    Point,
}

";

fn library(version: usize) -> String {
    let mut source = String::from(TYPES);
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
fn a_returned_form_with_one_value_on_both_versions_is_not_credited() -> Result<(), String> {
    let root =
        std::env::temp_dir().join(format!("ripr-returned-form-20956-{}", std::process::id()));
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
                matches!(text("/probe/family"), Some("return_value" | "match_arm"))
                    && text("/canonical_gap/owner") == Some(owner.as_str())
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
