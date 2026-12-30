//! RIPR-SPEC-0027 / #22428: a returned `a == b` of two parameters made strict
//! or loose answers alike on both versions for every pair of values but a
//! loosely-and-not-strictly equal one, so an exact assertion on a call with two
//! equal values is not credit for the edit. A call with such a pair keeps it.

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

/// A whole-file unified diff between two texts that differ in one line.
fn one_line_diff(before: &str, after: &str) -> Result<(String, usize), String> {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    if old.len() != new.len() {
        return Err("the two versions must have the same line count".to_string());
    }
    let changed: Vec<usize> = (0..old.len()).filter(|at| old[*at] != new[*at]).collect();
    let [at] = changed.as_slice() else {
        return Err(format!("expected one changed line, found {changed:?}"));
    };
    let mut diff = format!(
        "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,{} +1,{} @@\n",
        old.len(),
        new.len()
    );
    for (index, line) in old.iter().enumerate() {
        if index == *at {
            diff.push_str(&format!("-{line}\n+{}\n", new[index]));
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    Ok((diff, at + 1))
}

/// The class `ripr check` reports for the one changed line of `f`, with
/// `body` as the statements of the only test, and its first missing line.
fn class(before: &str, after: &str, body: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-ts-strictness-pair-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let (diff, line) = one_line_diff(before, after)?;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"name":"probe","type":"module","devDependencies":{"vitest":"^3.2.4"}}"#,
    )?;
    write_file(root, "src/m.ts", after)?;
    write_file(
        root,
        "test/m.test.ts",
        &format!(
            "import {{ it, expect }} from \"vitest\";\nimport {{ f }} from \"../src/m\";\n\nit(\"t\", () => {{\n{body}\n}});\n"
        ),
    )?;
    write_file(root, "change.diff", &diff)?;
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
    assert_eq!(findings.len(), 1, "one changed owner: {report}");
    let finding = findings.first().ok_or("missing finding")?;
    // Fixture construction: the probe is the changed line of `src/m.ts`, and
    // extraction relates the test with an exact assertion.
    assert_eq!(finding["probe"]["file"], "src/m.ts", "{finding}");
    assert_eq!(finding["probe"]["line"], line, "{finding}");
    assert_eq!(
        finding["related_tests"][0]["oracle_strength"], "strong",
        "extraction still sees an exact assertion: {finding}"
    );
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing class: {finding}"))
}

fn source(operator: &str) -> String {
    format!("export function f(a?: any, b?: any): boolean {{\n  return a {operator} b;\n}}\n")
}

#[test]
fn a_strictness_swap_tested_only_with_alike_values_is_not_credited() -> Result<(), String> {
    for (name, old, new, body) in [
        (
            "equal numbers",
            "==",
            "===",
            "  expect(f(1, 1)).toBe(true);",
        ),
        (
            "equal strings",
            "==",
            "===",
            "  expect(f(\"x\", \"x\")).toBe(true);",
        ),
        (
            "loosened, equal numbers",
            "===",
            "==",
            "  expect(f(2, 2)).toBe(true);",
        ),
        (
            "inequality, equal numbers",
            "!=",
            "!==",
            "  expect(f(1, 1)).toBe(false);",
        ),
        (
            "a non-literal argument",
            "==",
            "===",
            "  const one = Number(\"1\");\n  expect(f(one, \"1\")).toBe(true);",
        ),
        (
            "a hex string",
            "==",
            "===",
            "  expect(f(16, \"0x10\")).toBe(true);",
        ),
    ] {
        let class = class(&source(old), &source(new), body)?;
        assert_eq!(class, "weakly_exposed", "{name}");
    }
    Ok(())
}

#[test]
fn a_loosely_not_strictly_equal_pair_keeps_credit() -> Result<(), String> {
    for (name, old, new, body) in [
        (
            "number and numeric string",
            "==",
            "===",
            "  expect(f(1, \"1\")).toBe(true);",
        ),
        (
            "null and undefined",
            "==",
            "===",
            "  expect(f(null, undefined)).toBe(true);",
        ),
        (
            "loosened, number and string",
            "===",
            "==",
            "  expect(f(1, \"1\")).toBe(false);",
        ),
        (
            "zero and the empty string",
            "!=",
            "!==",
            "  expect(f(0, \"\")).toBe(false);",
        ),
        (
            "one of two calls separates",
            "==",
            "===",
            "  expect(f(1, 1)).toBe(true);\n  expect(f(true, 1)).toBe(true);",
        ),
        (
            "a cast around the literal",
            "==",
            "===",
            "  expect(f(1, \"1\" as any)).toBe(true);",
        ),
        (
            "an angle cast",
            "==",
            "===",
            "  expect(f(<any>1, \"1\")).toBe(true);",
        ),
    ] {
        assert_eq!(
            class(&source(old), &source(new), body)?,
            "exposed",
            "{name}"
        );
    }
    Ok(())
}

/// A body that rewrites a compared parameter before the comparison compares
/// other values than the call passes, so no call is read as a witness.
#[test]
fn a_parameter_rewritten_above_the_comparison_earns_nothing() -> Result<(), String> {
    let source = |operator: &str| {
        format!(
            "export function f(a?: any, b?: any): boolean {{\n  a = String(a);\n  b = String(b);\n  return a {operator} b;\n}}\n"
        )
    };
    assert_eq!(
        class(
            &source("=="),
            &source("==="),
            "  expect(f(1, \"1\")).toBe(true);"
        )?,
        "weakly_exposed"
    );
    Ok(())
}
