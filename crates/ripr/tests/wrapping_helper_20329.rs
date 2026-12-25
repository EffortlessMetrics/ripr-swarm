//! #20329: a test's helper wraps the changed function's value and the assertion
//! reads only the shape: `assert_eq!(wrap(over(10)).is_ok(), true);` beside
//! `fn wrap(v: bool) -> Result<bool, ()> { Ok(v) }`. It passes on both versions
//! of `over`. So does `over(10).map(|_| 7).await`, whose closure drops the
//! value. A helper that chooses the shape from the value shows the change.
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

const HELPERS: &str = "
    fn wrap(v: bool) -> Result<bool, ()> {
        Ok(v)
    }
    fn ids(v: Vec<bool>) -> Vec<bool> {
        v
    }
    fn listed(v: bool) -> Vec<bool> {
        vec![v]
    }
    fn list(v: bool) -> [bool; 1] {
        [v]
    }
    fn same<T>(v: T) -> T {
        v
    }
    fn only(v: bool) -> Option<bool> {
        if v { Some(v) } else { None }
    }
    fn kept(v: Vec<bool>) -> Vec<bool> {
        v.into_iter().filter(|v| *v).collect()
    }
    fn text(v: bool) -> String {
        v.to_string()
    }
    async fn later<F: Future<Output = bool>>(future: F) -> Result<bool, ()> {
        Ok(future.await)
    }
";

/// The test's statements with `F` for the owner's name.
const ROWS: &[(Reading, &str)] = &[
    (Blind, "assert_eq!(wrap(F(10)).is_ok(), true);"),
    (Blind, "assert_eq!(ids(vec![F(10)]).len(), 1);"),
    (Blind, "assert_eq!(listed(F(10)).len(), 1);"),
    (Blind, "assert_eq!(list(F(10)).is_empty(), false);"),
    (Blind, "assert_eq!(same(vec![F(10)]).len(), 1);"),
    (Catches, "assert_eq!(wrap(F(10)).unwrap(), false);"),
    (Catches, "assert_eq!(wrap(F(10)), Ok(false));"),
    (Catches, "assert_eq!(ids(vec![F(10)]), vec![false]);"),
    (Catches, "assert_eq!(listed(F(10)), [false]);"),
    (Catches, "assert_eq!(same(F(10)), false);"),
    (Catches, "assert_eq!(only(F(10)).is_some(), false);"),
    (Catches, "assert_eq!(kept(vec![F(10)]).len(), 0);"),
    (Catches, "assert_eq!(text(F(10)).len(), 5);"),
    (Blind, "let r = wrap(F(10)); assert!(r.is_ok());"),
    (Blind, "assert!(!wrap(F(10)).is_err());"),
    (Blind, "assert!(listed(F(10)).len() == 1);"),
    (Blind, "assert_eq!(listed(F(10)).iter().count(), 1);"),
    // Any other read of the wrapper may show the value.
    (Catches, "assert_eq!(wrap(F(10)).ok(), Some(false));"),
    (Catches, "assert_eq!(wrap(F(10)).map(|v| !v), Ok(true));"),
    (
        Catches,
        "assert_eq!(wrap(F(10)).map_or(0, |v| v as u8), 0);",
    ),
    (
        Catches,
        "assert_eq!(wrap(F(10)).ok().filter(|v| *v).is_some(), false);",
    ),
    (
        Catches,
        "assert_eq!(listed(F(10)).iter().any(|v| *v), false);",
    ),
    (
        Catches,
        "assert_eq!(listed(F(10)).iter().filter(|v| **v).count(), 0);",
    ),
    (
        Catches,
        "assert_eq!(listed(F(10)).iter().max(), Some(&false));",
    ),
    (Catches, "assert_eq!(listed(F(10))[0], false);"),
    (
        Catches,
        "let mut m = listed(F(10)); m.retain(|v| *v); assert_eq!(m.len(), 0);",
    ),
];

/// The same for an `async` owner `G`, with `futures::FutureExt` in scope.
const ASYNC_ROWS: &[(Reading, &str)] = &[
    (Blind, "assert_eq!(G(10).map(|_| 7).await, 7);"),
    (Blind, "assert_eq!(G(10).then(|_| async { 7 }).await, 7);"),
    (Blind, "assert_eq!(later(G(10)).await.is_ok(), true);"),
    (Catches, "assert_eq!(G(10).map(|over| over).await, false);"),
    (Catches, "assert_eq!(G(10).map(|over| !over).await, true);"),
    (Catches, "assert_eq!(later(G(10)).await, Ok(false));"),
];

fn library(comparison: &str) -> String {
    let mut source = String::new();
    for index in 0..ROWS.len() + ASYNC_ROWS.len() {
        let keyword = if index < ROWS.len() { "" } else { "async " };
        source.push_str(&format!(
            "pub {keyword}fn owner_{index}(n: u32) -> bool {{\n    n {comparison} 10\n}}\n\n"
        ));
    }
    source.push_str("#[cfg(test)]\nmod tests {\n    use super::*;\n    use futures::FutureExt;\n");
    source.push_str(HELPERS);
    for (index, (_, test)) in ROWS.iter().chain(ASYNC_ROWS).enumerate() {
        let test = test
            .replace("F(", &format!("owner_{index}("))
            .replace("G(", &format!("owner_{index}("));
        let (attribute, keyword) = if index < ROWS.len() {
            ("test", "")
        } else {
            ("tokio::test", "async ")
        };
        source.push_str(&format!(
            "\n    #[{attribute}]\n    {keyword}fn row_{index}() {{\n        {test}\n    }}\n"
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
fn classes() -> Result<Vec<Vec<String>>, String> {
    let root =
        std::env::temp_dir().join(format!("ripr-wrapping-helper-20329-{}", std::process::id()));
    let (before, after) = (library(">"), library(">="));
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dev-dependencies]\nfutures = \"0.3\"\ntokio = { version = \"1\", features = [\"macros\", \"rt\"] }\n\n[workspace]\n",
    )?;
    write(&root.join("src/lib.rs"), &after)?;
    write(&root.join("change.patch"), &patch(&before, &after))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root"])
        .arg(&root)
        .arg("--diff")
        .arg(root.join("change.patch"))
        .args(["--format", "json"])
        // The whole report: the default size budget drops the last rows.
        .env("RIPR_CHECK_FINDINGS_BYTES", "0")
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
    Ok((0..ROWS.len() + ASYNC_ROWS.len())
        .map(|index| {
            let owner = format!("fn owner_{index}(");
            let changed = after
                .lines()
                .position(|line| line.starts_with("pub ") && line.contains(&owner))
                .map(|at| at as u64 + 2);
            findings
                .iter()
                .filter(|finding| {
                    finding.pointer("/probe/family").and_then(Value::as_str) == Some("predicate")
                        && finding.pointer("/probe/line").and_then(Value::as_u64) == changed
                })
                .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .collect())
}

#[test]
fn a_helper_that_wraps_the_value_lends_its_shape_no_credit() -> Result<(), String> {
    let found = classes()?;
    let wrong: Vec<String> = ROWS
        .iter()
        .chain(ASYNC_ROWS)
        .zip(&found)
        .filter(|((reading, _), found)| {
            found.len() != 1 || (found[0] == "exposed") != (*reading == Catches)
        })
        .map(|((reading, test), found)| format!("{reading:?} {test}: {found:?}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
