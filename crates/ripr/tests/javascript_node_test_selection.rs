//! #17986: a `node:test` file the package's `node --test` script does not
//! select never runs, so its tests earn no credit.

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

const OWNER: &str = "function price(q) {\n  return q * 4;\n}\nmodule.exports = { price };\n";

const DIFF: &str = "diff --git a/lib/calc.js b/lib/calc.js\n--- a/lib/calc.js\n+++ b/lib/calc.js\n@@ -1,4 +1,4 @@\n function price(q) {\n-  return q * 3;\n+  return q * 4;\n }\n module.exports = { price };\n";

const NODE_TEST: &str =
    "const test = require('node:test');\nconst assert = require('node:assert');\n";

/// What `ripr check` reads for the changed return.
struct Reading {
    class: String,
    names_selection: bool,
}

/// One project: `manifests` are (directory, manifest text) pairs, and the
/// pinning test is written to `test_file` with `header` above it.
fn read(manifests: &[(&str, &str)], test_file: &str, header: &str) -> Result<Reading, String> {
    read_with(manifests, test_file, header, &[])
}

/// [`read`] with `extra` (path, text) files beside the pinning test.
fn read_with(
    manifests: &[(&str, &str)],
    test_file: &str,
    header: &str,
    extra: &[(&str, &str)],
) -> Result<Reading, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-node-test-selection-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['javascript']\n")?;
    for (directory, manifest) in manifests {
        write_file(root, &format!("{directory}package.json"), manifest)?;
    }
    write_file(root, "lib/calc.js", OWNER)?;
    for (path, text) in extra {
        write_file(root, path, text)?;
    }
    let depth = test_file.matches('/').count();
    let owner = format!("{}lib/calc", "../".repeat(depth));
    let owner = if depth == 0 {
        format!("./{owner}")
    } else {
        owner
    };
    write_file(
        root,
        test_file,
        &format!(
            "{header}const {{ price }} = require('{owner}');\ntest('price', () => {{\n  assert.strictEqual(price(2), 6);\n}});\n"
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
    assert_eq!(findings.len(), 1, "one changed line: {report}");
    let finding = findings.first().ok_or("missing finding")?;
    // Fixture construction: the changed statement is the return on line 2,
    // and the pinning test is related to it.
    assert_eq!(finding["probe"]["file"], "lib/calc.js", "{finding}");
    assert_eq!(finding["probe"]["line"], 2, "{finding}");
    assert!(finding.to_string().contains(test_file), "{finding}");
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("missing class: {finding}"))?;
    Ok(Reading {
        class: class.to_string(),
        names_selection: finding
            .to_string()
            .contains("outside what the package's `node --test` script runs"),
    })
}

fn manifest(scripts: &str) -> String {
    format!(r#"{{"name":"calc","version":"1.0.0","scripts":{scripts}}}"#)
}

#[test]
fn a_file_the_script_does_not_select_earns_no_credit() -> Result<(), String> {
    for (scripts, test_file) in [
        (r#"{"test":"node --test"}"#, "lib/calc.spec.js"),
        (r#"{"test":"node --test"}"#, "__tests__/calc.js"),
        (r#"{"test":"node --test"}"#, "tests/calc.js"),
        (
            r#"{"test":"node --test \"test/**/*.test.js\""}"#,
            "spec/calc.test.js",
        ),
        (
            r#"{"test":"node --test test/*.test.js"}"#,
            "test/fixtures/calc.test.js",
        ),
        (
            r#"{"test":"node --test test/ok.test.js"}"#,
            "test/calc.test.js",
        ),
        (r#"{"test":"node --test --test-only"}"#, "lib/calc.spec.js"),
    ] {
        let reading = read(&[("", &manifest(scripts))], test_file, NODE_TEST)?;
        assert_eq!(reading.class, "static_unknown", "{scripts} {test_file}");
        assert!(reading.names_selection, "{scripts} {test_file}");
    }
    Ok(())
}

#[test]
fn a_selected_file_keeps_its_credit() -> Result<(), String> {
    for (scripts, test_file) in [
        (r#"{"test":"node --test"}"#, "test/calc.js"),
        (r#"{"test":"node --test"}"#, "lib/calc.test.js"),
        (
            r#"{"test":"node --test \"test/**/*.test.js\""}"#,
            "test/deep/calc.test.js",
        ),
        (
            r#"{"test":"node --test test/ok.test.js lib/calc.spec.js"}"#,
            "lib/calc.spec.js",
        ),
        (r#"{"test":"node --test lib"}"#, "lib/calc.spec.js"),
    ] {
        let reading = read(&[("", &manifest(scripts))], test_file, NODE_TEST)?;
        assert_eq!(reading.class, "exposed", "{scripts} {test_file}");
        assert!(!reading.names_selection, "{scripts} {test_file}");
    }
    Ok(())
}

#[test]
fn a_script_or_file_this_rule_does_not_read_keeps_its_reading() -> Result<(), String> {
    for scripts in [
        // Another script may run the file.
        r#"{"test":"node --test","test:spec":"node --test lib/calc.spec.js"}"#,
        // More than one command.
        r#"{"test":"node --test && node --test lib/calc.spec.js"}"#,
        // A flag outside the table.
        r#"{"test":"node --import ./setup.js --test"}"#,
        // A glob dialect this rule does not match.
        r#"{"test":"node --test \"lib/*.{spec,test}.js\""}"#,
        // No `--test`: the script runs one file, which may load others.
        r#"{"test":"node test/ok.test.js"}"#,
        // No test script at all.
        r#"{"build":"node build.js"}"#,
    ] {
        let reading = read(&[("", &manifest(scripts))], "lib/calc.spec.js", NODE_TEST)?;
        assert_eq!(reading.class, "exposed", "{scripts}");
        assert!(!reading.names_selection, "{scripts}");
    }
    // A manifest above the package selects the file by its default patterns.
    let reading = read(
        &[
            ("", &manifest(r#"{"test":"node --test"}"#)),
            ("test/", &manifest(r#"{"test":"node --test unit"}"#)),
        ],
        "test/calc.js",
        NODE_TEST,
    )?;
    assert_eq!(reading.class, "exposed");
    assert!(!reading.names_selection);
    Ok(())
}

#[test]
fn a_selected_test_that_only_calls_the_owner_does_not_lend_the_unselected_assertion()
-> Result<(), String> {
    let smoke = "const test = require('node:test');\nconst { price } = require('../lib/calc');\ntest('smoke', () => { price(2); });\n";
    let reading = read_with(
        &[("", &manifest(r#"{"test":"node --test"}"#))],
        "lib/calc.spec.js",
        NODE_TEST,
        &[("test/smoke.test.js", smoke)],
    )?;
    assert_ne!(reading.class, "exposed");
    // Control: the same pair with the pinning test selected keeps its credit.
    let reading = read_with(
        &[("", &manifest(r#"{"test":"node --test"}"#))],
        "lib/calc.test.js",
        NODE_TEST,
        &[("test/smoke.test.js", smoke)],
    )?;
    assert_eq!(reading.class, "exposed");
    Ok(())
}

#[test]
fn a_file_a_selected_file_loads_or_that_only_mentions_node_test_keeps_its_credit()
-> Result<(), String> {
    // A selected entry file requires the unselected one, so its tests run.
    let reading = read_with(
        &[("", &manifest(r#"{"test":"node --test"}"#))],
        "lib/calc.spec.js",
        NODE_TEST,
        &[("test/all.test.js", "require('../lib/calc.spec.js');\n")],
    )?;
    assert_eq!(reading.class, "exposed");
    assert!(!reading.names_selection);
    // A comment or a string that mentions `node:test` is not a load.
    let other_runner = "// Migrated from 'node:test'.\nconst label = \"node:test\";\nconst { test } = require('vitest');\nconst assert = require('node:assert');\n";
    let reading = read(
        &[("", &manifest(r#"{"test":"node --test"}"#))],
        "lib/calc.spec.js",
        other_runner,
    )?;
    assert_eq!(reading.class, "exposed");
    assert!(!reading.names_selection);
    Ok(())
}
