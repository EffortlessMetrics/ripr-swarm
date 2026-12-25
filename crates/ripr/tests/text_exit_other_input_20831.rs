//! #20831: a changed `return "0sec"` read `exposed` from a test of another
//! input whose answer has the same text (`assert_eq!(f(3), "0sec")`). That test
//! passes on both versions, so the shared text is no evidence that the call
//! took the changed exit. A test whose call takes that exit keeps its credit.
//!
//! Each row is one owner whose first `"0s"` becomes `"0sec"` and one test of
//! it in `tests/`. `cargo test` ran every row on both versions when the table
//! was written: the `Alike` tests pass on both and the `Apart` tests fail on
//! the old one.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// The test's calls return one value on both versions.
    Alike,
    /// The assertion tells the versions apart.
    Apart,
}
use Reading::{Alike, Apart};

/// The owner's return type, its old body, and the test statements with `F` for
/// the owner's name.
type Row = (Reading, &'static str, &'static str, &'static str);

const TEXT: &str =
    "if n == 0 {\n        return \"0s\";\n    }\n    if n > 2 { \"0sec\" } else { \"0s\" }";
const SOME: &str = "if n == 0 {\n        return Some(\"0s\");\n    }\n    if n > 2 { Some(\"0sec\") } else { Some(\"0s\") }";
const BRANCH: &str = "if n > 2 {\n        \"0s\"\n    } else {\n        \"0sec\"\n    }";

const ROWS: &[Row] = &[
    (Alike, "&'static str", TEXT, "assert_eq!(F(3), \"0sec\");"),
    (
        Alike,
        "&'static str",
        TEXT,
        "let got = F(3);\n    assert_eq!(got, \"0sec\");",
    ),
    (
        Alike,
        "&'static str",
        TEXT,
        "assert_eq!(F(3), \"0sec\");\n    assert_eq!(F(1), \"0s\");",
    ),
    (Alike, "&'static str", TEXT, "assert_eq!(\"0sec\", F(3));"),
    (
        Alike,
        "String",
        "if n == 0 {\n        return \"0s\".to_string();\n    }\n    if n > 2 { \"0sec\".to_string() } else { \"0s\".to_string() }",
        "assert_eq!(F(3), \"0sec\");",
    ),
    (
        Alike,
        "Option<&'static str>",
        SOME,
        "assert_eq!(F(3), Some(\"0sec\"));",
    ),
    (
        Alike,
        "Result<&'static str, String>",
        "if n == 0 {\n        return Ok(\"0s\");\n    }\n    if n > 2 { Ok(\"0sec\") } else { Ok(\"0s\") }",
        "assert_eq!(F(3), Ok(\"0sec\"));",
    ),
    (Alike, "&'static str", BRANCH, "assert_eq!(F(1), \"0sec\");"),
    (
        Alike,
        "&'static str",
        "if n == 0 {\n        return \"0s\";\n    }\n    if n == 1 {\n        return \"0sec\";\n    }\n    \"many\"",
        "assert_eq!(F(1), \"0sec\");",
    ),
    (
        Alike,
        "&'static str",
        "if n == 0 {\n        return \"0s\";\n    }\n    match n {\n        1 => \"one\",\n        _ => \"0sec\",\n    }",
        "assert_eq!(F(3), \"0sec\");",
    ),
    (Apart, "&'static str", TEXT, "assert_eq!(F(0), \"0sec\");"),
    (
        Apart,
        "&'static str",
        TEXT,
        "let got = F(0);\n    assert_eq!(got, \"0sec\");",
    ),
    (
        Apart,
        "&'static str",
        TEXT,
        "assert_eq!(F(3), \"0sec\");\n    assert_eq!(F(0), \"0sec\");",
    ),
    (
        Apart,
        "Option<&'static str>",
        SOME,
        "assert_eq!(F(0), Some(\"0sec\"));",
    ),
    (
        Apart,
        "&'static str",
        TEXT,
        "assert_eq!((F(3), F(0)), (\"0sec\", \"0sec\"));",
    ),
    (
        Apart,
        "&'static str",
        TEXT,
        "const ZERO: u64 = 0;\n    assert_eq!(F(ZERO), \"0sec\");",
    ),
    (
        Apart,
        "&'static str",
        TEXT,
        "for n in [0, 3] {\n        assert_eq!(F(n), \"0sec\");\n    }",
    ),
    (Apart, "&'static str", BRANCH, "assert_eq!(F(3), \"0sec\");"),
];

fn library(changed: bool) -> String {
    let mut source = String::new();
    for (index, (_, returned, body, _)) in ROWS.iter().enumerate() {
        let body = if changed {
            body.replacen("\"0s\"", "\"0sec\"", 1)
        } else {
            body.to_string()
        };
        source.push_str(&format!(
            "pub fn owner_{index}(n: u64) -> {returned} {{\n    {body}\n}}\n\n"
        ));
    }
    source
}

fn tests() -> String {
    let mut source = String::from("use app::*;\n");
    for (index, (.., test)) in ROWS.iter().enumerate() {
        let test = test.replace("F(", &format!("owner_{index}("));
        source.push_str(&format!("\n#[test]\nfn row_{index}() {{\n    {test}\n}}\n"));
    }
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
fn a_text_shared_with_another_exit_does_not_credit_a_changed_return() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-text-exit-20831-{}", std::process::id()));
    let (before, after) = (library(false), library(true));
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write(&root.join("src/lib.rs"), &after)?;
    write(&root.join("tests/rows.rs"), &tests())?;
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
                text("/probe/family") == Some("return_value")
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
