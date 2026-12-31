//! #20595: an assertion after `tokio::join!` or `tokio::try_join!`. ripr took
//! either macro for one that may leave the test, refused every assertion after
//! it and asked for a test (`reachable_unrevealed`) that is already there. Both
//! macros poll their operands and yield the outputs, so the assertion runs.
//!
//! The tests share a file with one that pins its own owner exactly. Its
//! assertion is about another function and lends nothing to the others.
//!
//! Which output a compared name holds is not followed, so a test that compares
//! the outputs reads `weakly_exposed` whether it catches the change or not, as
//! it does for `let (a, b) = (f().await, g().await);`.
//!
//! Each row is one owner whose comparison moves by one. `cargo test` ran every
//! row on both versions when the table was written: the `Catches` tests fail
//! after the edit, the `Blind` tests pass on both.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reading {
    Catches,
    Blind,
}
use Reading::{Blind, Catches};

/// What the test does at runtime, the class ripr gives, and the test's
/// statements with `F` for the owner's name.
const ROWS: &[(Reading, &str, &str)] = &[
    (
        Catches,
        "weakly_exposed",
        "let (a, b) = tokio::join!(F(10), F(11));\n        assert_eq!((a, b), (false, true));",
    ),
    (
        Catches,
        "weakly_exposed",
        "let (a, _b) = tokio::join!(F(10), F(11));\n        assert!(!a);",
    ),
    (
        Catches,
        "weakly_exposed",
        "let both = tokio::join!(F(10), F(11));\n        assert_eq!(both, (false, true));",
    ),
    (
        Catches,
        "weakly_exposed",
        "let r: Result<(bool, bool), ()> =\n            tokio::try_join!(async { Ok(F(10).await) }, async { Ok(true) });\n        assert_eq!(r, Ok((false, true)));",
    ),
    (
        Catches,
        "exposed",
        "let _both = tokio::join!(F(11), F(12));\n        assert_eq!(F(10).await, false);",
    ),
    (
        Blind,
        "weakly_exposed",
        "let (_a, b) = tokio::join!(F(10), F(11));\n        assert_eq!(b, true);",
    ),
    (
        Blind,
        "weakly_exposed",
        "let (a, b) = tokio::join!(F(10), async { true });\n        assert!(b);\n        let _ = a;",
    ),
    (
        Blind,
        "weakly_exposed",
        "let r: Result<(bool, bool), ()> =\n            tokio::try_join!(async { Err(()) }, async { Ok(F(10).await) });\n        assert_eq!(r, Err(()));",
    ),
    (
        Blind,
        "weakly_exposed",
        "let r: Result<(bool, bool), ()> =\n            tokio::try_join!(async { Ok(F(10).await) }, async { Ok(true) });\n        assert!(r.is_ok());",
    ),
    (
        Blind,
        "weakly_exposed",
        "let _both = tokio::join!(F(11), F(10));\n        assert_eq!(F(12).await, true);",
    ),
    (
        Catches,
        "reachable_unrevealed",
        "let ((), ()) = tokio::join!(async { return }, async {});\n        assert_eq!(F(10).await, false);",
    ),
];

/// `head` goes ahead of the owners.
fn library(comparison: &str, head: &str) -> String {
    let mut source = String::from(head);
    for index in 0..ROWS.len() {
        source.push_str(&format!(
            "pub async fn owner_{index}(n: u32) -> bool {{\n    n {comparison} 10\n}}\n\n"
        ));
    }
    source.push_str("#[cfg(test)]\nmod tests {\n    use super::*;\n");
    for (index, (.., test)) in ROWS.iter().enumerate() {
        let test = test.replace("F(", &format!("owner_{index}("));
        source.push_str(&format!(
            "\n    #[tokio::test]\n    async fn row_{index}() {{\n        {test}\n    }}\n"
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

/// The class of each owner's predicate finding.
fn classes(name: &str, head: &str) -> Result<Vec<Vec<String>>, String> {
    let root = std::env::temp_dir().join(format!("ripr-{name}-20595-{}", std::process::id()));
    let (before, after) = (library(">", head), library(">=", head));
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dev-dependencies]\ntokio = { version = \"1\", features = [\"macros\", \"rt\"] }\n\n[workspace]\n",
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
    Ok((0..ROWS.len())
        .map(|index| {
            let owner = format!("owner_{index}");
            findings
                .iter()
                .filter(|finding| {
                    let text = |path: &str| finding.pointer(path).and_then(Value::as_str);
                    text("/probe/family") == Some("predicate")
                        && text("/canonical_gap/owner") == Some(owner.as_str())
                })
                .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .collect())
}

#[test]
fn an_assertion_after_a_join_macro_runs() -> Result<(), String> {
    let found = classes("join-macro", "")?;
    let wrong: Vec<String> = ROWS
        .iter()
        .zip(&found)
        .filter(|((runtime, class, _), found)| {
            found != &&[class.to_string()] || (*runtime == Blind && *class == "exposed")
        })
        .map(|((runtime, class, test), found)| {
            format!("{runtime:?} {test}: {found:?}, expected {class}")
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

/// A `tokio` or a `join` of the file's own may expand to anything.
#[test]
fn a_join_macro_that_may_not_be_tokios_stays_refused() -> Result<(), String> {
    for head in ["mod fake;\nuse fake::tokio;\n\n", "use fake::*;\n\n"] {
        let found = classes("fake-join", head)?;
        assert!(
            found
                .iter()
                .flatten()
                .all(|class| class == "reachable_unrevealed" || class == "static_unknown"),
            "{head}: {found:?}"
        );
    }
    Ok(())
}
