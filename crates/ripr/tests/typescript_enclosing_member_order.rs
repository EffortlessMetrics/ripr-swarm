//! #21405: when the changed line sits in a method of an object that an outer
//! function builds, the tests that call that method are named first.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const DIFF: &str = "diff --git a/src/store.ts b/src/store.ts\n--- a/src/store.ts\n+++ b/src/store.ts\n@@ -3,5 +3,5 @@\n   return {\n     read: () => state,\n     apply: (next: number) => {\n-      if (next > limit) {\n+      if (next >= limit) {\n         state = limit\n";
const OWNER: &str = "export function createStore(limit: number) {\n  let state = 0\n  return {\n    read: () => state,\n    apply: (next: number) => {\n      if (next >= limit) {\n        state = limit\n      }\n    },\n  }\n}\n";

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The finding for the changed condition, given the body of the test in the
/// alphabetically later file. The earlier file only reads the initial state.
fn finding(later_body: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-enclosing-member-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
    )?;
    write_file(root, "src/store.ts", OWNER)?;
    for (file, name, body) in [
        ("a", "starts empty", "expect(store.read()).toBe(0)"),
        ("b", "later file", later_body),
    ] {
        write_file(
            root,
            &format!("test/{file}.test.ts"),
            &format!(
                "import {{ expect, it }} from 'vitest'\nimport {{ createStore }} from '../src/store'\nit('{name}', () => {{\n  const store = createStore(5)\n  {body}\n}})\n"
            ),
        )?;
    }
    write_file(root, "change.diff", DIFF)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let finding = report["findings"]
        .as_array()
        .and_then(|findings| findings.iter().find(|row| row["probe"]["line"] == 6))
        .cloned()
        .ok_or_else(|| format!("no finding on the changed condition: {report}"))?;
    // Fixture construction: both tests relate to the outer function alike.
    let rows = finding["related_tests"]
        .as_array()
        .ok_or_else(|| format!("no related tests: {finding}"))?;
    assert_eq!(rows.len(), 2, "{finding}");
    assert_eq!(
        rows[0]["relation_reason"], rows[1]["relation_reason"],
        "{finding}"
    );
    Ok(finding)
}

#[test]
fn a_test_that_calls_the_changed_method_is_named_first() -> Result<(), String> {
    let found = finding("store.apply(9)\n  expect(store.read()).toBe(5)")?;
    assert_eq!(found["related_tests"][0]["name"], "later file", "{found}");
    // The order is display only: `apply(9)` does not reach the boundary.
    assert_eq!(found["classification"], "weakly_exposed", "{found}");
    Ok(())
}

#[test]
fn a_local_collection_method_call_does_not_outrank_the_changed_method() -> Result<(), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-enclosing-member-set-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
    )?;
    write_file(
        root,
        "src/store.ts",
        "export function createStore(limit: number) {\n  let state = 0\n  return {\n    read: () => state,\n    add: (next: number) => {\n      if (next >= limit) {\n        state = limit\n      }\n    },\n  }\n}\n",
    )?;
    write_file(
        root,
        "change.diff",
        "diff --git a/src/store.ts b/src/store.ts\n--- a/src/store.ts\n+++ b/src/store.ts\n@@ -6,1 +6,1 @@\n-      if (next > limit) {\n+      if (next >= limit) {\n",
    )?;
    for (file, name, body) in [
        ("a", "starts empty", "expect(store.read()).toBe(0)"),
        ("b", "set add only", "const z = new Set()\n  z.add(9)"),
        (
            "c",
            "store add",
            "store.add(9)\n  expect(store.read()).toBe(5)",
        ),
    ] {
        write_file(
            root,
            &format!("test/{file}.test.ts"),
            &format!(
                "import {{ expect, it }} from 'vitest'\nimport {{ createStore }} from '../src/store'\nit('{name}', () => {{\n  const store = createStore(5)\n  {body}\n}})\n"
            ),
        )?;
    }
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let finding = report["findings"]
        .as_array()
        .and_then(|findings| findings.iter().find(|row| row["probe"]["line"] == 6))
        .cloned()
        .ok_or_else(|| format!("no finding on the changed condition: {report}"))?;
    assert_eq!(
        finding["related_tests"][0]["name"], "store add",
        "{finding}"
    );
    Ok(())
}

#[test]
fn a_mention_that_is_not_a_call_keeps_the_file_order() -> Result<(), String> {
    for body in [
        "// store.apply(9)\n  expect(store.read()).toBe(0)",
        "store.reapply?.(9)\n  expect(store.read()).toBe(0)",
    ] {
        let found = finding(body)?;
        assert_eq!(found["related_tests"][0]["name"], "starts empty", "{found}");
    }
    Ok(())
}
