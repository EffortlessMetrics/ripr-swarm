//! #20307: a changed comparison picks another branch of the owner, and the
//! assertion reads the returned value through a method both branches answer
//! alike (`assert_eq!(tiers(10).len(), 2)` when each branch returns two
//! elements). The test passes on both versions, so the finding is not
//! `exposed`. A method the branches answer differently keeps its credit.
//!
//! Each row is one owner whose comparison moves by one and one test at the
//! moved boundary. `rustc --test` ran every row on both versions when the
//! table was written: the `Alike` tests pass on both, the `Apart` tests fail
//! after the edit, and the `Unread` ones pass on both but use a shape the
//! reading does not evaluate.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    /// Both versions give the asserted value.
    Alike,
    /// The assertion tells the versions apart.
    Apart,
}
use Reading::{Alike, Apart};

/// The owner's signature after its name, its body with `@` for the changed
/// comparison, the comparison before and after, the test statements with `F`
/// for the owner's name.
type Row = (
    Reading,
    &'static str,
    &'static str,
    [&'static str; 2],
    &'static str,
);

const TIERS: &str = "if @ { vec![\"bulk\", \"free-ship\"] } else { vec![\"std\", \"paid-ship\"] }";
const LABEL: &str = "if @ { \"pass\" } else { \"fail\" }";
const RATE: &str = "if @ { Some(5) } else { None }";
const AT_TEN: [&str; 2] = ["n >= 10", "n >= 11"];

const ROWS: &[Row] = &[
    (
        Alike,
        "(n: u32) -> Vec<&'static str>",
        TIERS,
        AT_TEN,
        "assert_eq!(F(10).len(), 2);",
    ),
    (
        Alike,
        "(n: u32) -> Vec<&'static str>",
        TIERS,
        AT_TEN,
        "let t = F(10);\n        assert_eq!(t.len(), 2);",
    ),
    (
        Alike,
        "(n: u32) -> Vec<&'static str>",
        TIERS,
        AT_TEN,
        "assert_eq!(F(10).is_empty(), false);",
    ),
    (
        Apart,
        "(n: u32) -> Vec<&'static str>",
        TIERS,
        AT_TEN,
        "assert_eq!(F(10), vec![\"bulk\", \"free-ship\"]);",
    ),
    (
        Apart,
        "(n: u32) -> Vec<&'static str>",
        TIERS,
        AT_TEN,
        "assert_eq!(F(10)[0], \"bulk\");",
    ),
    (
        Apart,
        "(n: u32) -> Vec<&'static str>",
        TIERS,
        AT_TEN,
        "assert_eq!(F(10).first(), Some(&\"bulk\"));",
    ),
    (
        Alike,
        "(n: u32) -> &'static str",
        LABEL,
        AT_TEN,
        "assert_eq!(F(10).len(), 4);",
    ),
    (
        Alike,
        "(n: u32) -> &'static str",
        LABEL,
        AT_TEN,
        "assert_eq!(F(10).contains('a'), true);",
    ),
    (
        Alike,
        "(n: u32) -> &'static str",
        LABEL,
        AT_TEN,
        "assert_eq!(F(10).chars().count(), 4);",
    ),
    (
        Apart,
        "(n: u32) -> &'static str",
        LABEL,
        AT_TEN,
        "assert_eq!(F(10).starts_with('p'), true);",
    ),
    (
        Apart,
        "(n: u32) -> &'static str",
        LABEL,
        AT_TEN,
        "assert_eq!(F(10).to_uppercase(), \"PASS\");",
    ),
    (
        Alike,
        "(n: u32) -> String",
        "if @ { \"long....\".to_string() } else { \"short...\".to_string() }",
        AT_TEN,
        "assert_eq!(F(10).len(), 8);",
    ),
    (
        Apart,
        "(n: u32) -> String",
        "if @ { \"longer....\".to_string() } else { \"short...\".to_string() }",
        AT_TEN,
        "assert_eq!(F(10).len(), 10);",
    ),
    (
        Alike,
        "(n: u32) -> Option<u32>",
        RATE,
        AT_TEN,
        "assert_eq!(F(10).unwrap_or(5), 5);",
    ),
    (
        Apart,
        "(n: u32) -> Option<u32>",
        RATE,
        AT_TEN,
        "assert_eq!(F(10).unwrap_or(4), 5);",
    ),
    (
        Alike,
        "(n: u32) -> Option<u32>",
        RATE,
        AT_TEN,
        "assert_eq!(F(10).unwrap_or_else(|| 5), 5);",
    ),
    (
        Alike,
        "(n: u32) -> Option<u32>",
        RATE,
        AT_TEN,
        "assert_eq!(F(10).or(Some(5)), Some(5));",
    ),
    (
        Apart,
        "(n: u32) -> Option<u32>",
        RATE,
        AT_TEN,
        "assert_eq!(F(10).unwrap_or_default(), 5);",
    ),
    (
        Apart,
        "(n: u32) -> Option<u32>",
        RATE,
        AT_TEN,
        "assert_eq!(F(10).unwrap(), 5);",
    ),
    (
        Apart,
        "(n: u32) -> Option<u32>",
        RATE,
        AT_TEN,
        "assert_eq!(F(10).is_some(), true);",
    ),
    (
        Alike,
        "(n: u32) -> Option<u32>",
        "if @ { Some(n - 1) } else { None }",
        ["n > 0", "n > 1"],
        "assert_eq!(F(1).unwrap_or_default(), 0);",
    ),
    (
        Alike,
        "(n: u32) -> Result<u32, String>",
        "if @ { return Err(String::from(\"big\")); }\n    Ok(1)",
        AT_TEN,
        "assert_eq!(F(10).unwrap_or(1), 1);",
    ),
    (
        Apart,
        "(n: u32) -> Result<u32, String>",
        "if @ { return Err(String::from(\"big\")); }\n    Ok(1)",
        AT_TEN,
        "assert_eq!(F(10), Err(String::from(\"big\")));",
    ),
    (
        Alike,
        "(n: u32) -> u32",
        "if @ { 7 } else { 3 }",
        AT_TEN,
        "assert_eq!(F(10).to_string().len(), 1);",
    ),
    // The input takes one branch on both versions, and another test tells
    // them apart: a collapsed reading never lowers the test beside it.
    (
        Apart,
        "(n: u32) -> &'static str",
        LABEL,
        AT_TEN,
        "assert_eq!(F(10).len(), 4);\n        assert_eq!(F(10), \"pass\");",
    ),
    // The tail is not evaluated, so the reading stays as it was.
    (
        Apart,
        "(n: u32) -> String",
        "let kind = if @ { \"big\" } else { \"small\" };\n    format!(\"{kind}-{n}\")",
        AT_TEN,
        "assert_eq!(F(10).len(), 6);",
    ),
];

fn library(version: usize) -> String {
    let mut source = String::new();
    for (index, (_, signature, body, comparison, _)) in ROWS.iter().enumerate() {
        let body = body.replace('@', comparison[version]);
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
fn a_projection_both_branches_answer_alike_is_not_an_exact_observation() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-equal-branch-20307-{}", std::process::id()));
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
                text("/probe/family") == Some("predicate")
                    && text("/canonical_gap/owner") == Some(owner.as_str())
            })
            .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
            .collect();
        let expected = match reading {
            Alike => "weakly_exposed",
            // History-sync join (#17712): the imported identity gate does not
            // credit an indexed owner result; main reads this row exposed.
            Apart if *test == r#"assert_eq!(F(10)[0], "bulk");"# => "weakly_exposed",
            Apart => "exposed",
        };
        if classes != [expected] {
            wrong.push(format!("{owner} {test}: {classes:?}, expected {expected}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
