#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! #17390: Vitest boundary-input credit for signed literal operands.

use super::TypeScriptAdapter;
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::analysis::language::adapter::LanguageAdapter;
use crate::analysis::language::typescript::tests::{
    ts_analysis_options, ts_unique_tempdir, ts_write_file,
};
use crate::config::OraclePolicy;
use crate::domain::{ExposureClass, Finding};
use std::path::PathBuf;

const HEAD: &str =
    "import { expect, it } from \"vitest\";\nimport { below } from \"../src/below\";\n";

fn below_source(guard: &str) -> String {
    format!(
        "export function below(n: number): boolean {{\n{guard}\n    return true;\n  }}\n  return false;\n}}\n"
    )
}

fn analyze(label: &str, removed: &str, added: &str, asserts: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/below.ts"), &below_source(added))?;
    ts_write_file(
        &root.join("tests/below.test.ts"),
        &format!("{HEAD}\nit(\"below\", () => {{\n{asserts}\n}});\n"),
    )?;
    let changed = ChangedFile {
        path: PathBuf::from("src/below.ts"),
        added_lines: vec![ChangedLine {
            line: 2,
            text: added.to_string(),
            new_side_line: 2,
        }],
        removed_lines: vec![ChangedLine {
            line: 2,
            text: removed.to_string(),
            new_side_line: 2,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 2)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

#[test]
fn vitest_test_fn_shape_from_final_review() -> Result<(), String> {
    let root = ts_unique_tempdir("final-review-shape")?;
    let source = "export function below(n: number): boolean {\n  if (n <= -1) {\n    return true;\n  }\n  return false;\n}\n";
    ts_write_file(&root.join("src/b.ts"), source)?;
    ts_write_file(
        &root.join("tests/b.test.ts"),
        "import { test, expect } from \"vitest\";\nimport { below } from \"../src/b\";\ntest(\"t\", () => {\n  expect(below(-1)).toBe(true);\n});\n",
    )?;
    let changed = ChangedFile {
        path: PathBuf::from("src/b.ts"),
        added_lines: vec![ChangedLine {
            line: 2,
            text: "  if (n <= -1) {".to_string(),
            new_side_line: 2,
        }],
        removed_lines: vec![ChangedLine {
            line: 2,
            text: "  if (n < -1) {".to_string(),
            new_side_line: 2,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 2)
        .ok_or("expected finding on changed guard")?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn vitest_minus_one_matches_issue_reproduction() -> Result<(), String> {
    let finding = analyze(
        "minus-one",
        "  if (n < -1) {",
        "  if (n <= -1) {",
        "  expect(below(-1)).toBe(true);",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn zero_hits_negative_zero_literal_boundary() -> Result<(), String> {
    let finding = analyze(
        "minus-zero",
        "  if (n < -0) {",
        "  if (n <= -0) {",
        "  expect(below(0)).toBe(true);",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn large_bigint_off_boundary_stays_weakly_exposed() -> Result<(), String> {
    let finding = analyze(
        "bigint-off",
        "  if (n < 9007199254740993n) {",
        "  if (n <= 9007199254740993n) {",
        "  expect(below(9007199254740992n)).toBe(true);",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn large_bigint_exact_boundary_reads_exposed() -> Result<(), String> {
    let finding = analyze(
        "bigint-on",
        "  if (n < 9007199254740993n) {",
        "  if (n <= 9007199254740993n) {",
        "  expect(below(9007199254740993n)).toBe(true);",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn off_boundary_input_stays_non_exposed() -> Result<(), String> {
    let finding = analyze(
        "off-boundary",
        "  if (n < -1) {",
        "  if (n <= -1) {",
        "  expect(below(-2)).toBe(true);",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}
