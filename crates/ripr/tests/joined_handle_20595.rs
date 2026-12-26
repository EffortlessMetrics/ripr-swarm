//! #20595: a test spawns the thread or task that holds its assertion, keeps the
//! handle in a `let`, and joins it in a later statement. `h.join().unwrap()`
//! and `h.await.unwrap()` re-raise the panic on the test, as the chained
//! spelling does, so the assertion counts. A handle whose panic is lost gives
//! no credit.
//!
//! Each row is one owner whose comparison moves by one and one test at the
//! moved boundary. `cargo test` ran every row on both versions when the table
//! was written: the `Joined` tests fail after the edit, the `Lost` tests pass
//! on both.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Panic {
    /// It reaches the test.
    Joined,
    /// The test passes whatever the assertion does.
    Lost,
}
use Panic::{Joined, Lost};

/// The test's statements with `F` for the owner's name.
const THREADS: &[(Panic, &str)] = &[
    (
        Joined,
        "std::thread::spawn(|| assert_eq!(F(10), false)).join().unwrap();",
    ),
    (
        Joined,
        "let h = std::thread::spawn(|| assert_eq!(F(10), false));\n        h.join().unwrap();",
    ),
    (
        Joined,
        "let h = std::thread::spawn(move || {\n            assert_eq!(F(10), false);\n        });\n        let _ = 1 + 1;\n        h.join().expect(\"the thread failed\");",
    ),
    (
        Lost,
        "let h = std::thread::spawn(|| assert_eq!(F(10), false));\n        let _ = h.join();",
    ),
    (
        Lost,
        "let h = std::thread::spawn(|| assert_eq!(F(10), false));\n        h.join().ok();",
    ),
    (
        Lost,
        "let h = std::thread::spawn(|| assert_eq!(F(10), false));\n        drop(h);",
    ),
    (
        Lost,
        "let h = std::thread::spawn(|| assert_eq!(F(10), false));\n        if std::env::args().count() == 0 {\n            h.join().unwrap();\n        }",
    ),
    (
        Lost,
        "let h = std::thread::spawn(|| assert_eq!(F(10), false));\n        if std::env::args().count() > 0 {\n            return;\n        }\n        h.join().unwrap();",
    ),
    (
        Lost,
        "let h = std::thread::spawn(|| assert_eq!(F(10), false));\n        drop(h);\n        let h = std::thread::spawn(|| ());\n        h.join().unwrap();",
    ),
];

const TASKS: &[(Panic, &str)] = &[
    (
        Joined,
        "tokio::spawn(async { assert_eq!(F(10).await, false) }).await.unwrap();",
    ),
    (
        Joined,
        "let h = tokio::spawn(async { assert_eq!(F(10).await, false) });\n        h.await.unwrap();",
    ),
    (
        Joined,
        "let task = tokio::spawn(async move {\n            assert_eq!(F(10).await, false);\n        });\n        tokio::task::yield_now().await;\n        task.await.expect(\"the task failed\");",
    ),
    (
        Lost,
        "let h = tokio::spawn(async { assert_eq!(F(10).await, false) });\n        h.await.ok();",
    ),
    (
        Lost,
        "let h = tokio::spawn(async { assert_eq!(F(10).await, false) });\n        let _ = h.await;",
    ),
    (
        Lost,
        "let _h = tokio::spawn(async { assert_eq!(F(10).await, false) });",
    ),
    (
        Lost,
        "let h = tokio::spawn(async { assert_eq!(F(10).await, false) });\n        h.abort();\n        let _ = h.await.map_err(|error| error.is_cancelled());",
    ),
    (
        Lost,
        "let h = tokio::spawn(async { assert_eq!(F(10).await, false) });\n        let done = async { h.await.unwrap() };\n        drop(done);",
    ),
];

fn rows() -> impl Iterator<Item = (Panic, &'static str, bool)> {
    let threads = THREADS.iter().map(|(panic, test)| (*panic, *test, false));
    threads.chain(TASKS.iter().map(|(panic, test)| (*panic, *test, true)))
}

fn library(comparison: &str) -> String {
    let mut source = String::new();
    for (index, (.., task)) in rows().enumerate() {
        let keyword = if task { "async fn" } else { "fn" };
        source.push_str(&format!(
            "pub {keyword} owner_{index}(n: u32) -> bool {{\n    n {comparison} 10\n}}\n\n"
        ));
    }
    source.push_str("#[cfg(test)]\nmod tests {\n    use super::*;\n");
    for (index, (_, test, task)) in rows().enumerate() {
        let test = test.replace("F(", &format!("owner_{index}("));
        let head = if task {
            "#[tokio::test]\n    async fn"
        } else {
            "#[test]\n    fn"
        };
        source.push_str(&format!(
            "\n    {head} row_{index}() {{\n        {test}\n    }}\n"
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
fn an_assertion_on_a_spawned_thread_counts_when_its_bound_handle_is_joined() -> Result<(), String> {
    let root =
        std::env::temp_dir().join(format!("ripr-joined-handle-20595-{}", std::process::id()));
    let (before, after) = (library(">"), library(">="));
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
    let mut wrong = Vec::new();
    for (index, (panic, test, _)) in rows().enumerate() {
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
        let right = match panic {
            Joined => classes == ["exposed"],
            Lost => classes.len() == 1 && classes != ["exposed"] && classes != ["weakly_exposed"],
        };
        if !right {
            wrong.push(format!("{owner} {panic:?} {test}: {classes:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
