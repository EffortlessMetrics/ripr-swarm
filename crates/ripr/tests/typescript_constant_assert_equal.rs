//! RIPR-SPEC-0243 / #22926: a changed key of a module constant that a test
//! reads as the actual value of a node:assert or chai equality assertion is
//! read like `expect(...)`. Another key, `assert.ok`, `notStrictEqual`, a
//! derived value and the expected-value position lend nothing.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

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

const OLD: &str = "const codes = {\n  A: 500,\n  B: 1\n}\nmodule.exports = codes\n";
const NEW: &str = "const codes = {\n  A: 501,\n  B: 1\n}\nmodule.exports = codes\n";
const DIFF: &str = "diff --git a/src/k.js b/src/k.js\n--- a/src/k.js\n+++ b/src/k.js\n@@ -2 +2 @@\n-  A: 500,\n+  A: 501,\n";

/// The classes `ripr check` reports for the changed key, with `body` as the
/// statements of the only node:test test.
fn classes(body: &str) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-ts-constant-assert-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    assert_ne!(OLD, NEW, "premise: the key changes");
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"name":"probe","type":"commonjs"}"#,
    )?;
    write_file(root, "src/k.js", NEW)?;
    write_file(
        root,
        "test/k.test.js",
        &format!(
            "const test = require('node:test')\nconst assert = require('node:assert')\nconst codes = require('../src/k')\ntest('t', () => {{\n  {body}\n}})\n"
        ),
    )?;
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
            "ripr check exited {}:\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))?;
    // Fixture construction: every finding is on the changed key.
    for finding in findings {
        assert_eq!(finding["probe"]["file"], "src/k.js", "{finding}");
        assert_eq!(finding["probe"]["line"], 2, "{finding}");
    }
    let mut classes: Vec<String> = findings
        .iter()
        .filter_map(|finding| finding["classification"].as_str().map(str::to_string))
        .collect();
    classes.sort();
    classes.dedup();
    if classes.is_empty() {
        return Err(format!("no finding on the changed key: {report}"));
    }
    Ok(classes)
}

#[test]
fn an_equality_assertion_on_the_changed_key_reads_like_expect() -> Result<(), String> {
    for body in [
        "assert.strictEqual(codes.A, 501)",
        "assert.equal(codes.A, 501)",
        "assert.deepStrictEqual(codes, { A: 501, B: 1 })",
    ] {
        assert_eq!(classes(body)?, ["exposed"], "{body}");
    }
    Ok(())
}

#[test]
fn other_reads_of_the_constant_stay_weak() -> Result<(), String> {
    for body in [
        "assert.strictEqual(codes.B, 1)",
        "assert.ok(codes.A)",
        "assert.notStrictEqual(codes.A, 7)",
        "assert.strictEqual(Object.keys(codes).length, 2)",
        "assert.strictEqual(501, codes.A)",
        "myassert.strictEqual(codes.A, 501)",
        // The oracle reader does not count the loose deep comparison as an
        // exact one, so it is no opener either.
        "assert.deepEqual(codes, { A: 501, B: 1 })",
        "// assert.strictEqual(codes.A, 501)\n  assert.ok(codes.A)",
        // Both sides read the changed key, so the check passes on both
        // versions, as `expect(codes.A).toBe(codes.A)` does.
        "assert.strictEqual(codes.A, codes.A)",
        "assert.deepStrictEqual(codes.A, codes.A, 'same')",
        "assert.equal(codes.A,  codes.A)",
    ] {
        assert_eq!(classes(body)?, ["weakly_exposed"], "{body}");
    }
    Ok(())
}
