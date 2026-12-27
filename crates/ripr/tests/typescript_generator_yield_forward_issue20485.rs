//! #20485: exact-value oracles through local `function*` helpers that yield owner calls.
#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::{error::Error, fs, process::Command};

const PICK: &str = r#"export function pick(from: number, to: number): number {
  if (to < from) {
    throw new RangeError("empty");
  }
  return from;
}"#;

fn findings(test_body: &str) -> Result<Vec<Value>, Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("test"))?;
    fs::write(
        root.join("package.json"),
        r#"{"type":"module","devDependencies":{"vitest":"^4.1.11"}}"#,
    )?;
    let after = PICK.replace("to < from", "to <= from");
    fs::write(root.join("src/m.ts"), format!("{after}\n"))?;
    fs::write(
        root.join("test/m.test.ts"),
        format!(
            "import {{ expect, test }} from 'vitest';\nimport {{ pick }} from '../src/m';\n{test_body}\n"
        ),
    )?;
    let count = PICK.lines().count();
    let mut patch = format!(
        "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,{count} +1,{count} @@\n"
    );
    for (left, right) in PICK.lines().zip(
        PICK.replace("to < from", "to <= from")
            .lines()
            .collect::<Vec<_>>()
            .into_iter(),
    ) {
        if left == right {
            patch.push_str(&format!(" {right}\n"));
        } else {
            patch.push_str(&format!("-{left}\n+{right}\n"));
        }
    }
    fs::write(root.join("diff.patch"), patch)?;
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
    Ok(report["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter(|row| row["probe"]["family"] == "predicate")
        .cloned()
        .collect())
}

#[test]
fn repro_same_value_is_exposed() -> Result<(), Box<dyn Error>> {
    let tests = r#"function* many(a: number, b: number) {
  for (let i = 0; i < 3; i++) yield pick(a, b);
}
test("same value", () => {
  for (const v of many(10, 10)) {
    expect(v).toBe(10);
  }
});"#;
    let rows = findings(tests)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["classification"], "exposed");
    let related = rows[0]["related_tests"]
        .as_array()
        .ok_or("missing related_tests")?;
    let same = related
        .iter()
        .find(|row| {
            row["name"]
                .as_str()
                .is_some_and(|name| name.contains("same value"))
        })
        .ok_or("missing same value related test")?;
    assert_eq!(same["oracle_kind"], "exact_value");
    Ok(())
}

#[test]
fn wrong_boundary_inputs_stay_weak() -> Result<(), Box<dyn Error>> {
    let tests = r#"function* many(a: number, b: number) {
  for (let i = 0; i < 3; i++) yield pick(a, b);
}
test("same value", () => {
  for (const v of many(0, 10)) {
    expect(v).toBe(10);
  }
});"#;
    assert_ne!(findings(tests)?[0]["classification"], "exposed");
    Ok(())
}

#[test]
fn discarded_pick_stays_weak() -> Result<(), Box<dyn Error>> {
    let tests = r#"function* many(a: number, b: number) {
  pick(a, b);
  yield 10;
}
test("same value", () => {
  for (const v of many(10, 10)) {
    expect(v).toBe(10);
  }
});"#;
    assert_ne!(findings(tests)?[0]["classification"], "exposed");
    Ok(())
}

#[test]
fn unrelated_assertion_variable_stays_weak() -> Result<(), Box<dyn Error>> {
    let tests = r#"function* many(a: number, b: number) {
  for (let i = 0; i < 3; i++) yield pick(a, b);
}
test("same value", () => {
  let x = 10;
  for (const v of many(10, 10)) {
    expect(x).toBe(10);
  }
});"#;
    assert_ne!(findings(tests)?[0]["classification"], "exposed");
    Ok(())
}
