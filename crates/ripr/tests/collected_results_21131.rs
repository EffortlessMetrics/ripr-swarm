//! #21131: a test keeps the results of several calls in one local and compares
//! only the one the change leaves alone: `let both = vec![over(10), over(11)];
//! assert_eq!(both[1], true);` beside `n > 10` changed to `n >= 10`. The test
//! passes on both versions, so it observes nothing of the change. The same
//! local compared where the change shows keeps its credit.
//!
//! Each row is one owner and one test. `cargo test` ran every row on both
//! versions when the table was written: the `Alike` tests pass on both and the
//! `Apart` tests fail on the new one.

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

/// The test's statements with `F` for the owner's name.
const ROWS: &[(Reading, &str)] = &[
    (
        Alike,
        "let both = vec![F(10), F(11)];\n        assert_eq!(both[1], true);",
    ),
    (
        Alike,
        "let both = [F(10), F(11)];\n        assert_eq!(both[1], true);",
    ),
    (
        Alike,
        "let both = Some((F(10), F(11)));\n        assert_eq!(both.unwrap().1, true);",
    ),
    (
        Alike,
        "let both = (F(10) & false, F(11));\n        assert_eq!(both, (false, true));",
    ),
    (
        Alike,
        "let both = (F(10) | true, F(11));\n        assert_eq!(both, (true, true));",
    ),
    (
        Alike,
        "let both = (F(10) as u8 / 2, F(11));\n        assert_eq!(both, (0, true));",
    ),
    (
        Alike,
        "let both = ([F(10)].len(), F(11));\n        assert_eq!(both, (1, true));",
    ),
    (
        Apart,
        "let both = vec![F(10), F(11)];\n        assert_eq!(both[0], false);",
    ),
    (
        Apart,
        "let both = [F(10), F(11)];\n        assert_eq!(both[0], false);",
    ),
    (
        Apart,
        "let both = Some((F(10), F(11)));\n        assert_eq!(both.unwrap().0, false);",
    ),
    (
        Apart,
        "let both = (F(10) & true, F(11));\n        assert_eq!(both, (false, true));",
    ),
    (
        Apart,
        "let both = (F(10) as u8 / 1, F(11));\n        assert_eq!(both, (0, true));",
    ),
    (
        Apart,
        "let both = vec![F(10), F(11)];\n        assert_eq!(both, vec![false, true]);",
    ),
    (
        Apart,
        "let both = vec![F(10), F(11)];\n        assert_eq!(both[1], true);\n        if both[0] {\n            panic!(\"10 is not over\");\n        }",
    ),
];

fn library(version: usize) -> String {
    let comparison = [">", ">="][version];
    let mut source = String::new();
    for index in 0..ROWS.len() {
        source.push_str(&format!(
            "pub fn owner_{index}(n: u32) -> bool {{\n    n {comparison} 10\n}}\n\n"
        ));
    }
    source.push_str("#[cfg(test)]\nmod tests {\n    use super::*;\n\n");
    for (index, (_, test)) in ROWS.iter().enumerate() {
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
fn one_of_several_collected_results_is_judged_on_its_own() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-collected-21131-{}", std::process::id()));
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
    for (index, (reading, test)) in ROWS.iter().enumerate() {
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
            Apart => "exposed",
        };
        if classes.is_empty() || classes.iter().any(|class| *class != expected) {
            wrong.push(format!("{owner} {test}: {classes:?}, expected {expected}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
