//! RIPR-SPEC-0087 (#21886). An edit that makes a limit throw asks for the
//! throw at that limit, not for a value the call cannot return.
#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::{error::Error, fs, process::Command};

const THROW: &str = "throw new RangeError('too big');";
const VITEST: &str = "import { expect, it } from 'vitest';\nimport { load } from '../src/r';\nit('t', () => {\n  expect(load(49)).toBe('ok');\n  // here\n});\n";
const NODE: &str = "import assert from 'node:assert/strict';\nimport { test } from 'node:test';\nimport { load } from '../src/r';\ntest('t', () => {\n  assert.strictEqual(load(49), 'ok');\n});\n";
const AVA: &str = "import test from 'ava';\nimport { load } from '../src/r';\ntest('t', (t) => {\n  t.is(load(49), 'ok');\n});\n";

/// The one finding for `if (n <old> 50)` changed to `if (n <new> 50)`.
fn finding(old: &str, new: &str, throw: &str, test: &str) -> Result<Value, Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("test"))?;
    fs::write(
        root.join("package.json"),
        r#"{"type":"module","devDependencies":{"vitest":"^4.1.11"}}"#,
    )?;
    let head = "export function load(n: number): string {";
    let rest = format!("    {throw}\n  }}\n  return 'ok';\n}}\n");
    fs::write(
        root.join("src/r.ts"),
        format!("{head}\n  if (n {new} 50) {{\n{rest}"),
    )?;
    fs::write(root.join("test/r.test.ts"), test)?;
    let context: String = rest.lines().map(|line| format!(" {line}\n")).collect();
    fs::write(
        root.join("diff.patch"),
        format!(
            "diff --git a/src/r.ts b/src/r.ts\n--- a/src/r.ts\n+++ b/src/r.ts\n@@ -1,6 +1,6 @@\n {head}\n-  if (n {old} 50) {{\n+  if (n {new} 50) {{\n{context}"
        ),
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--root", ".", "--diff", "diff.patch", "--json"])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout)?;
    let [finding] = report["findings"]
        .as_array()
        .ok_or("missing findings")?
        .as_slice()
    else {
        return Err(format!("expected one finding: {}", report["summary"]).into());
    };
    Ok(finding.clone())
}

/// The first `assertion_shape` anywhere in `value`.
fn shape(value: &Value) -> Option<&str> {
    match value {
        Value::Object(map) => map
            .get("assertion_shape")
            .and_then(Value::as_str)
            .or_else(|| map.values().find_map(shape)),
        Value::Array(items) => items.iter().find_map(shape),
        _ => None,
    }
}

#[test]
fn a_limit_that_starts_to_throw_asks_for_the_throw_and_closes_with_it() -> Result<(), Box<dyn Error>>
{
    let before = finding(">", ">=", THROW, VITEST)?;
    assert_eq!(before["classification"], "weakly_exposed");
    let asked = shape(&before).ok_or("no assertion shape")?;
    assert_eq!(asked, r#"expect(() => load(50)).toThrow("too big")"#);
    // The suggestion, pasted as printed, closes the finding.
    let after = finding(
        ">",
        ">=",
        THROW,
        &VITEST.replace("// here", &format!("{asked};")),
    )?;
    assert_eq!(after["classification"], "exposed");
    Ok(())
}

#[test]
fn the_throw_is_asked_for_in_the_words_of_the_test_library() -> Result<(), Box<dyn Error>> {
    for (throw, test, expected) in [
        (
            THROW,
            NODE,
            r#"assert.throws(() => load(50), { message: "too big" })"#,
        ),
        (
            THROW,
            AVA,
            r#"t.throws(() => load(50), { message: "too big" })"#,
        ),
        // Without a message ripr can read, the class it throws.
        (
            "throw new RangeError(`over ${n}`);",
            VITEST,
            "expect(() => load(50)).toThrow(RangeError)",
        ),
        (
            "throw new LimitError('too big');",
            VITEST,
            "expect(() => load(50)).toThrow(LimitError)",
        ),
        (
            "throw 'too big';",
            VITEST,
            "expect(() => load(50)).toThrow()",
        ),
    ] {
        let row = finding(">", ">=", throw, test)?;
        assert_eq!(shape(&row), Some(expected), "{throw}");
    }
    Ok(())
}

#[test]
fn a_limit_that_returns_a_value_still_asks_for_the_value() -> Result<(), Box<dyn Error>> {
    for (old, new, throw) in [
        // The edit lets 50 through.
        (">=", ">", THROW),
        // The branch returns.
        (">", ">=", "return 'over';"),
    ] {
        let row = finding(old, new, throw, VITEST)?;
        assert_eq!(
            shape(&row),
            Some("expect(load(50)).toBe(expected)"),
            "{old} to {new}: {throw}"
        );
        assert!(!row.to_string().contains("typescript_boundary_throws"));
    }
    Ok(())
}
