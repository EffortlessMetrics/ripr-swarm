#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! #22228: wrapped parameter writes before a boundary comparison withhold
//! `exposed` credit when the call's value may not reach the comparison.

use super::tests::{ts_analysis_options, ts_unique_tempdir, ts_write_file};
use super::*;
use crate::domain::{ExposureClass, Finding};
use std::path::PathBuf;

const HEAD: &str =
    "import { expect, it } from \"vitest\";\nimport { isBlank } from \"../src/isBlank\";\n";

fn run_edits(
    label: &str,
    line: usize,
    removed: &str,
    added: &str,
    source: &str,
    asserts: &str,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/isBlank.ts"), source)?;
    ts_write_file(
        &root.join("tests/isBlank.test.ts"),
        &format!("{HEAD}\nit(\"isBlank\", () => {{\n{asserts}\n}});\n"),
    )?;
    let changed = ChangedFile {
        path: PathBuf::from("src/isBlank.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: added.to_string(),
            new_side_line: line,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: removed.to_string(),
            new_side_line: line,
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
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: expected a finding on line {line}"))
}

fn guard_source(body: &str, guard: &str) -> String {
    format!(
        "export function isBlank(d: any): number {{\n{body}\n  {guard}\n    return 1;\n  }}\n  return 2;\n}}\n"
    )
}

#[test]
fn a_wrapped_write_before_the_operator_boundary_withholds_exposed() -> Result<(), String> {
    let removed = "  if (d > 3) {";
    let added = "  if (d >= 3) {";
    for (label, body, assertion) in [
        (
            "cast-assign",
            "  (d as any) = 9;",
            "  expect(isBlank(3)).toBe(1);",
        ),
        ("paren-incr", "  (d)++;", "  expect(isBlank(3)).toBe(1);"),
        ("prefix-incr", "  ++(d);", "  expect(isBlank(3)).toBe(1);"),
        (
            "non-null-assign",
            "  d! = 5;",
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "compound-cast",
            "  (d as number) += 1;",
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "destructure-array",
            "  ([d] = [9]);",
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "nested-wrappers",
            "  ((d as any)!) = 9;",
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "satisfies-assign",
            "  (d satisfies any) = 9;",
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "angle-paren-incr",
            "  (<any>d)++;",
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "destructure-paren-target",
            "  ([(d)] = [9]);",
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "destructure-cast-paren-target",
            "  ([(d as number)] = [9]);",
            "  expect(isBlank(3)).toBe(1);",
        ),
    ] {
        let source = guard_source(body, added);
        let finding = run_edits(label, 3, removed, added, &source, assertion)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn wrapped_read_or_later_write_keeps_operator_boundary_exposed() -> Result<(), String> {
    let removed = "  if (d > 3) {";
    let added = "  if (d >= 3) {";
    for (label, line, source, assertion) in [
        (
            "read-cast-binding",
            3,
            guard_source("  const y = (d as any);", added),
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "read-paren-in-array-literal",
            3,
            guard_source("  const arr = [(d)];", added),
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "condition-paren-then-other-increment",
            3,
            guard_source("  if (d) ++count;", added),
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "read-non-null-binding",
            3,
            guard_source("  const x = d!;", added),
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "write-after-guard",
            2,
            "export function isBlank(d: any): number {\n  if (d >= 3) {\n    return 1;\n  }\n  (d as any) = 9;\n  return 2;\n}\n".to_string(),
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "other-identifier",
            3,
            guard_source("  other = 9;", added),
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "member-write",
            3,
            guard_source("  (obj.d as any) = 9;", added),
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "inner-shadow",
            3,
            guard_source(
                "  function inner() { let local = 0; (local as any) = 9; }",
                added,
            ),
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "parenthesized-read",
            2,
            guard_source("", added),
            "  expect(isBlank(3)).toBe(1);",
        ),
        (
            "multiline-arrow-write-after-guard",
            4,
            "export const isBlank =\n  // note\n  (d: any) => {\n  if (d > 3) {\n    return 1;\n  }\n  (d as any) = 9;\n  return 2;\n};\n"
                .to_string(),
            "  expect(isBlank(3)).toBe(1);",
        ),
    ] {
        let finding = run_edits(label, line, removed, added, &source, assertion)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
    }
    Ok(())
}
