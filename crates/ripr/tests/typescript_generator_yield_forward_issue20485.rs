//! #20485: exact-value oracles through local `function*` helpers that yield owner calls.
#![cfg(feature = "lang-typescript")]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::{LanguageId, OracleKind, ProbeFamily};
use ripr::{CheckInput, ExposureClass, Finding};
use std::{error::Error, fs};

const PICK: &str = r#"export function pick(from: number, to: number): number {
  if (to < from) {
    throw new RangeError("empty");
  }
  return from;
}"#;

fn finding(test_body: &str) -> Result<Finding, Box<dyn Error>> {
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
    let diff_path = root.join("diff.patch");
    fs::write(&diff_path, patch)?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript];
    let report = check_workspace_with_config(
        CheckInput {
            root: root.to_path_buf(),
            diff_file: Some(diff_path),
            ..CheckInput::default()
        },
        &config,
    )?;
    report
        .findings
        .into_iter()
        .find(|row| row.probe.family == ProbeFamily::Predicate)
        .ok_or_else(|| "expected a predicate finding".into())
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
    let finding = finding(tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    let same_value = finding
        .related_tests
        .iter()
        .find(|row| row.name.contains("same value"))
        .ok_or("missing same value related test")?;
    assert_eq!(same_value.oracle_kind, OracleKind::ExactValue);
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
    assert_ne!(finding(tests)?.class, ExposureClass::Exposed);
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
    assert_ne!(finding(tests)?.class, ExposureClass::Exposed);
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
    assert_ne!(finding(tests)?.class, ExposureClass::Exposed);
    Ok(())
}
