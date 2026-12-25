//! #20595: `tokio_test::assert_ready!(task.poll())` yields the value of a ready
//! task and panics on a pending one. ripr took it for a macro that may leave
//! the test, refused every assertion around or after it and asked for a test
//! (`reachable_unrevealed`) that is already there.
//!
//! An assertion after the macro is read. One around it is read only as the
//! whole operand beside a constant, with the owner's own future as the task;
//! what else such an assertion holds may hide the value, so it stays refused.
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
        "exposed",
        "let mut task = tokio_test::task::spawn(F(10));\n        assert_eq!(tokio_test::assert_ready!(task.poll()), false);",
    ),
    (
        Catches,
        "exposed",
        "let mut task = tokio_test::task::spawn(F(10));\n        assert_eq!(tokio_test::assert_ready!(task.poll(), \"ten\"), false, \"ten\");",
    ),
    (
        Catches,
        "weakly_exposed",
        "let mut task = tokio_test::task::spawn(F(10));\n        assert!(!tokio_test::assert_ready!(task.poll()));",
    ),
    (
        Catches,
        "weakly_exposed",
        "let mut task = tokio_test::task::spawn(F(10));\n        let over = tokio_test::assert_ready!(task.poll());\n        assert_eq!(over, false);",
    ),
    (
        Blind,
        "weakly_exposed",
        "let mut task = tokio_test::task::spawn(F(10));\n        let over = tokio_test::assert_ready!(task.poll().map(|_| true));\n        assert_eq!(over, true);",
    ),
    (
        Blind,
        "weakly_exposed",
        "let mut task = tokio_test::task::spawn(F(10));\n        let mut other = tokio_test::task::spawn(F(11));\n        assert_eq!(tokio_test::assert_ready!(other.poll()), true);\n        let _ = task.poll();",
    ),
    (
        Blind,
        "weakly_exposed",
        "let mut task = tokio_test::task::spawn(F(12));\n        assert_eq!(tokio_test::assert_ready!(task.poll()), true);",
    ),
    (
        Blind,
        "reachable_unrevealed",
        "let mut task = tokio_test::task::spawn(F(10));\n        tokio_test::assert_ready!(task.poll());",
    ),
    (
        Blind,
        "reachable_unrevealed",
        "let mut task = tokio_test::task::spawn(F(10));\n        assert_eq!(tokio_test::assert_ready!(task.poll()) as u8 / 2, 0);",
    ),
    (
        Blind,
        "reachable_unrevealed",
        "let mut task = tokio_test::task::spawn(F(10));\n        assert_eq!(tokio_test::assert_ready!(task.poll()) || true, true);",
    ),
    (
        Blind,
        "reachable_unrevealed",
        "let mut task = tokio_test::task::spawn(F(10));\n        assert_eq!(tokio_test::assert_ready!(task.poll().map(|_| true)), true);",
    ),
    (
        Blind,
        "static_unknown",
        "let mut task = tokio_test::task::spawn(F(10));\n        let want = tokio_test::block_on(F(10));\n        assert_eq!(tokio_test::assert_ready!(task.poll()), want);",
    ),
    (
        Blind,
        "reachable_unrevealed",
        "let mut task = tokio_test::task::spawn(F(10));\n        let _ = task.poll();\n        let mut task = tokio_test::task::spawn(F(12));\n        assert_eq!(tokio_test::assert_ready!(task.poll()), true);",
    ),
    (
        Blind,
        "reachable_unrevealed",
        "let mut task = tokio_test::task::spawn(async {\n            F(10).await;\n            5\n        });\n        assert_eq!(tokio_test::assert_ready!(task.poll()), 5);",
    ),
    (
        Blind,
        "static_unknown",
        "async fn wrap(future: impl Future) -> u8 {\n            future.await;\n            3\n        }\n        let mut task = tokio_test::task::spawn(wrap(F(10)));\n        assert_eq!(tokio_test::assert_ready!(task.poll()), 3);",
    ),
];

/// The macro by the name the file imports.
const IMPORTED: &[(Reading, &str, &str)] = &[(
    Catches,
    "exposed",
    "use tokio_test::{assert_ready, task};\n        let mut job = task::spawn(F(10));\n        assert_eq!(assert_ready!(job.poll()), false);",
)];

/// `head` goes ahead of the owners.
fn library(comparison: &str, head: &str, rows: &[(Reading, &str, &str)]) -> String {
    let mut source = String::from(head);
    for index in 0..rows.len() {
        source.push_str(&format!(
            "pub async fn owner_{index}(n: u32) -> bool {{\n    n {comparison} 10\n}}\n\n"
        ));
    }
    source.push_str("#[cfg(test)]\nmod tests {\n    use super::*;\n");
    for (index, (.., test)) in rows.iter().enumerate() {
        let test = test.replace("F(", &format!("owner_{index}("));
        source.push_str(&format!(
            "\n    #[test]\n    fn row_{index}() {{\n        {test}\n    }}\n"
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
fn classes(
    name: &str,
    head: &str,
    rows: &[(Reading, &str, &str)],
) -> Result<Vec<Vec<String>>, String> {
    let root = std::env::temp_dir().join(format!("ripr-{name}-ready-20595-{}", std::process::id()));
    let (before, after) = (library(">", head, rows), library(">=", head, rows));
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dev-dependencies]\ntokio-test = \"0.4\"\n\n[workspace]\n",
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
    Ok((0..rows.len())
        .map(|index| {
            let owner = format!("pub async fn owner_{index}(");
            // Not every reading names a gap, so the line says which owner it is.
            let changed = after
                .lines()
                .position(|line| line.starts_with(&owner))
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
fn an_assertion_on_a_ready_task_is_read() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (name, rows) in [("assert-ready", ROWS), ("imported-ready", IMPORTED)] {
        for ((runtime, class, test), found) in rows.iter().zip(classes(name, "", rows)?) {
            if found != [class.to_string()] || (*runtime == Blind && *class == "exposed") {
                wrong.push(format!("{runtime:?} {test}: {found:?}, expected {class}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

/// A `tokio_test` of the file's own may expand to anything.
#[test]
fn a_macro_that_may_not_be_tokio_tests_stays_refused() -> Result<(), String> {
    for head in ["mod fake;\nuse fake::tokio_test;\n\n", "use fake::*;\n\n"] {
        let found = classes("fake-ready", head, ROWS)?;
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
