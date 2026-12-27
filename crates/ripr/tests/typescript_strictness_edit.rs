//! RIPR-SPEC-0027 / #20481: an edit that only makes an equality strict or loose
//! is tested only by an input that one of the two versions accepts.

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

/// What the report says about one edit of the first line of `isBlank`.
#[derive(Debug, PartialEq)]
struct Reading {
    exposed: bool,
    /// The missing check it names, when it names one.
    missing: Option<String>,
    /// The assertion of a finished repair, when it has one.
    repair: Option<String>,
}

/// Read `if (<old>) {` becoming `if (<new>) {` in `isBlank(<signature>)`, which
/// runs the line `above` first and returns 1 inside the block and 2 after it. `checks` are the body lines of
/// the one test.
fn read_after(
    above: &str,
    signature: &str,
    old: &str,
    new: &str,
    checks: &[&str],
) -> Result<Reading, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-strictness-edit-{}-{}",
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
        r#"{"type":"module","scripts":{"test":"vitest run"},"devDependencies":{"vitest":"*"}}"#,
    )?;
    let head = format!("export function isBlank({signature}): number {{");
    write_file(
        root,
        "src/m.ts",
        &format!("{head}\n  {above}\n  if ({new}) {{\n    return 1;\n  }}\n  return 2;\n}}\n"),
    )?;
    let checks: String = checks.iter().map(|check| format!("  {check}\n")).collect();
    write_file(
        root,
        "test/m.test.ts",
        &format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ isBlank }} from '../src/m';\nit('reads', () => {{\n{checks}}});\n"
        ),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,4 +1,4 @@\n {head}\n   {above}\n-  if ({old}) {{\n+  if ({new}) {{\n     return 1;\n"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "ripr check exited {}: {error}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let [finding] = report["findings"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    else {
        return Err(format!("expected one finding: {report}"));
    };
    let exposed = match finding["classification"].as_str() {
        Some("exposed") => true,
        Some("weakly_exposed") => false,
        _ => return Err(format!("the test must reach the change: {finding}")),
    };
    let ready = finding["preview_actionability"]["repair_packet_ready"] == true;
    Ok(Reading {
        exposed,
        missing: finding["missing_discriminators"][0]["value"]
            .as_str()
            .map(str::to_string),
        repair: ready
            .then(|| finding["typescript_repair_packet"]["assertion_shape"].as_str())
            .flatten()
            .map(str::to_string),
    })
}

fn read(signature: &str, old: &str, new: &str, checks: &[&str]) -> Result<Reading, String> {
    read_after("", signature, old, new, checks)
}

fn weak(missing: Option<&str>) -> Reading {
    Reading {
        exposed: false,
        missing: missing.map(str::to_string),
        repair: None,
    }
}

#[test]
fn a_strictness_edit_needs_an_input_only_one_equality_accepts() -> Result<(), String> {
    let at_null = "expect(isBlank(null)).toBe(1);";
    let at_a = "expect(isBlank('a')).toBe(2);";
    let open = "d?: unknown";
    // Both versions pass these tests.
    for (signature, old, new, checks, missing) in [
        (
            open,
            "d == null",
            "d === null",
            vec![at_null, at_a],
            Some("d == undefined"),
        ),
        (
            open,
            "d != null",
            "d !== null",
            vec!["expect(isBlank(null)).toBe(2);"],
            Some("d == undefined"),
        ),
        (
            open,
            "d == undefined",
            "d === undefined",
            vec!["expect(isBlank(undefined)).toBe(1);", at_a],
            Some("d == null"),
        ),
        (
            open,
            "d == 0",
            "d === 0",
            vec!["expect(isBlank(0)).toBe(1);"],
            Some("d == \"0\""),
        ),
        // No number, and no plain value, tells these apart.
        (
            "d: number",
            "d == 0",
            "d === 0",
            vec!["expect(isBlank(0)).toBe(1);"],
            None,
        ),
        (
            "d: string",
            "d == 'a'",
            "d === 'a'",
            vec!["expect(isBlank('a')).toBe(1);"],
            None,
        ),
        // The default replaces `undefined`.
        (
            "d: unknown = 3",
            "d == null",
            "d === null",
            vec!["expect(isBlank(undefined)).toBe(2);"],
            None,
        ),
    ] {
        assert_eq!(
            read(signature, old, new, &checks)?,
            weak(missing),
            "{signature}: {old} to {new}"
        );
    }
    // Only one version passes these.
    for (signature, old, new, check) in [
        (
            open,
            "d == null",
            "d === null",
            "expect(isBlank(undefined)).toBe(2);",
        ),
        (
            open,
            "d == null",
            "d === null",
            "expect(isBlank()).toBe(2);",
        ),
        (
            open,
            "d === undefined",
            "d == undefined",
            "expect(isBlank(null)).toBe(1);",
        ),
        (open, "d == 0", "d === 0", "expect(isBlank('0')).toBe(2);"),
        (
            "d: { x?: unknown }",
            "d.x == null",
            "d.x === null",
            "expect(isBlank({ x: undefined })).toBe(2);",
        ),
        (
            "d: { x?: unknown }",
            "d.x == null",
            "d.x === null",
            "expect(isBlank({})).toBe(2);",
        ),
    ] {
        let reading = read(signature, old, new, &[check])?;
        assert!(reading.exposed, "{check} for {old} to {new}: {reading:?}");
    }
    Ok(())
}

#[test]
fn a_call_that_never_brings_the_input_to_the_line_earns_nothing() -> Result<(), String> {
    let open = "d?: any, e?: any";
    // Both versions pass each of these.
    for (above, old, new, check) in [
        (
            "if (d === undefined) return 9;",
            "d == null",
            "d === null",
            "expect(isBlank(undefined)).toBe(9);",
        ),
        (
            "if (d === undefined) return 9;",
            "d == null",
            "d === null",
            "expect(isBlank()).toBe(9);",
        ),
        (
            "if (!d) { return 9; }",
            "d == 0",
            "d === 0",
            "expect(isBlank('')).toBe(9);",
        ),
        (
            "if (typeof d !== 'string') return 9;",
            "d == 0",
            "d === 0",
            "expect(isBlank(false)).toBe(9);",
        ),
        (
            "d = d ?? 5;",
            "d == null",
            "d === null",
            "expect(isBlank(undefined)).toBe(2);",
        ),
        (
            "d = String(d);",
            "d == 0",
            "d === 0",
            "expect(isBlank(false)).toBe(2);",
        ),
        (
            "if (d === undefined) d = null;",
            "d == null",
            "d === null",
            "expect(isBlank()).toBe(1);",
        ),
        (
            "if (e) return 4;",
            "d == null",
            "d === null",
            "expect(isBlank(undefined, true)).toBe(4);",
        ),
        (
            "switch (d) { case undefined: return 9; }",
            "d == null",
            "d === null",
            "expect(isBlank()).toBe(9);",
        ),
        (
            "if (e) { return 4; } else",
            "d == null",
            "d === null",
            "expect(isBlank(undefined, true)).toBe(4);",
        ),
    ] {
        let reading = read_after(above, open, old, new, &[check])?;
        assert!(!reading.exposed, "{above} {check}: {reading:?}");
        assert_eq!(reading.repair, None, "{above} {check}");
    }
    // The same call gets past these, so only one version passes.
    for (above, check) in [
        (
            "if (d === 1) return 9;",
            "expect(isBlank(undefined)).toBe(2);",
        ),
        (
            "if (e) return 4;",
            "expect(isBlank(undefined, false)).toBe(2);",
        ),
        ("if (e) return 4;", "expect(isBlank()).toBe(2);"),
        (
            "if (e) { return 4; } else",
            "expect(isBlank(undefined)).toBe(2);",
        ),
        (
            "{ if (e) return 4; }",
            "expect(isBlank(undefined)).toBe(2);",
        ),
        (
            "const seen = [d].length;",
            "expect(isBlank(undefined)).toBe(2);",
        ),
    ] {
        let reading = read_after(above, open, "d == null", "d === null", &[check])?;
        assert!(reading.exposed, "{above} {check}: {reading:?}");
    }
    // A default of `null` turns the omitted argument into the input.
    let reading = read(
        "d: unknown = null",
        "d == undefined",
        "d === undefined",
        &["expect(isBlank()).toBe(2);"],
    )?;
    assert!(reading.exposed, "{reading:?}");
    Ok(())
}

#[test]
fn a_joined_condition_must_let_the_input_decide() -> Result<(), String> {
    let at_null = "expect(isBlank(null)).toBe(2);";
    let reading = read(
        "d?: unknown",
        "d == null || d === 1",
        "d === null || d === 1",
        &["expect(isBlank()).toBe(2);"],
    )?;
    assert!(reading.exposed, "{reading:?}");
    // The default of the other parameter is its value.
    let reading = read(
        "d?: unknown, on = 1",
        "on === 1 && d == null",
        "on === 1 && d === null",
        &["expect(isBlank()).toBe(2);"],
    )?;
    assert!(reading.exposed, "{reading:?}");
    let blank = ("d === '' || d == undefined", "d === '' || d === undefined");
    let reading = read("d: unknown", blank.0, blank.1, &[at_null])?;
    assert!(reading.exposed, "{reading:?}");
    let reading = read(
        "d: unknown",
        blank.0,
        blank.1,
        &[
            "expect(isBlank(undefined)).toBe(1);",
            "expect(isBlank('')).toBe(1);",
        ],
    )?;
    assert_eq!(reading, weak(Some("d == null")));
    // `null` already takes the first clause, so both versions return 1.
    let reading = read(
        "d: unknown",
        "d === null || d == undefined",
        "d === null || d === undefined",
        &["expect(isBlank(null)).toBe(1);"],
    )?;
    assert_eq!(reading, weak(None));
    Ok(())
}

#[test]
fn the_repair_never_repeats_a_call_both_versions_answer_alike() -> Result<(), String> {
    let edit = ("d == null", "d === null");
    let loose = read(
        "d: unknown",
        edit.0,
        edit.1,
        &["expect(isBlank('a')).toBeTruthy();"],
    )?;
    assert_eq!(loose, weak(Some("d == undefined")));
    let guarded = read_after(
        "if (!d) return 9;",
        "d: unknown",
        edit.0,
        edit.1,
        &["expect(isBlank(undefined)).toBeGreaterThan(0);"],
    )?;
    assert_eq!(guarded, weak(None));
    // The control: a comparison edit still gets its finished repair.
    let control = read(
        "d: number",
        "d > 3",
        "d >= 3",
        &["expect(isBlank(5)).toBe(1);"],
    )?;
    assert_eq!(
        control.repair.as_deref(),
        Some("expect(isBlank(3)).toBe(expected)")
    );
    Ok(())
}
