//! A changed comparison that is one clause of a larger condition (#19510).
//!
//! `x >= 5 && enabled` is decided by `x` only when `enabled` holds, so a call
//! such as `pick(5, false)` returns the same value before and after the edit.
//! The boundary witness credits the clause's input only when every other
//! top-level clause is statically known to let the clause decide. Every case
//! runs `ripr check`, the production path, and every withheld shape has a
//! credited twin that differs only in the tested call.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The classification of the `pick` finding for an edit of `old` to the
/// condition `new` inside a `pick` owner with `params`, tested by `test_body`.
fn pick_class(
    label: &str,
    params: &str,
    (old, new): (&str, &str),
    test_body: &str,
) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-clause-witness-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let head = format!("export function pick({params}): string {{\n");
    let owner = format!("{head}  if ({new}) return \"a\";\n  return \"b\";\n}}\n");
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/pick.ts", &owner)?;
    write_file(
        root,
        "tests/pick.test.ts",
        &format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ pick }} from '../src/pick';\nit('pick', () => {{\n{test_body}\n}});\n"
        ),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/pick.ts b/src/pick.ts\n--- a/src/pick.ts\n+++ b/src/pick.ts\n@@ -1,4 +1,4 @@\n {}-  if ({old}) return \"a\";\n+  if ({new}) return \"a\";\n   return \"b\";\n }}\n",
            head
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{label}: run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{label}: ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{label}: check output is not JSON ({error})"))?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{label}: no findings array"))?;
    let finding = findings
        .iter()
        .find(|finding| {
            finding["probe"]["owner"]
                .as_str()
                .is_some_and(|owner| owner.ends_with("::pick"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `pick` in {findings:?}"))?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("{label}: finding has no classification"))
}

/// One `(label, params, (old, new) condition, test body, expected class)` row.
type Row<'a> = (&'a str, &'a str, (&'a str, &'a str), &'a str, &'a str);

fn check_rows(rows: &[Row<'_>]) -> Result<(), String> {
    let mut misses = Vec::new();
    for (label, params, edit, body, expected) in rows {
        let class = pick_class(label, params, *edit, body)?;
        if class != *expected {
            misses.push(format!("{label}: expected {expected}, got {class}"));
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}

const AND_PARAMS: &str = "x: number, enabled: boolean";
const AND_EDIT: (&str, &str) = ("x > 5 && enabled", "x >= 5 && enabled");
const OR_PARAMS: &str = "x: number, force: boolean";
const OR_EDIT: (&str, &str) = ("x > 5 || force", "x >= 5 || force");

#[test]
fn a_conjunct_that_keeps_the_clause_from_deciding_is_not_credited() -> Result<(), String> {
    check_rows(&[
        (
            "and-issue",
            AND_PARAMS,
            AND_EDIT,
            "  expect(pick(5, false)).toBe(\"b\");",
            "weakly_exposed",
        ),
        (
            "and-constant-only",
            AND_PARAMS,
            ("x > 5 && enabled", "x > 4 && enabled"),
            "  expect(pick(5, false)).toBe(\"b\");",
            "weakly_exposed",
        ),
        (
            "and-held",
            AND_PARAMS,
            AND_EDIT,
            "  expect(pick(5, true)).toBe(\"a\");",
            "exposed",
        ),
    ])
}

#[test]
fn a_disjunct_that_already_decides_is_not_credited() -> Result<(), String> {
    check_rows(&[
        (
            "or-twin",
            OR_PARAMS,
            OR_EDIT,
            "  expect(pick(5, true)).toBe(\"a\");",
            "weakly_exposed",
        ),
        (
            "or-held",
            OR_PARAMS,
            OR_EDIT,
            "  expect(pick(5, false)).toBe(\"a\");",
            "exposed",
        ),
    ])
}

#[test]
fn a_single_clause_condition_is_unchanged() -> Result<(), String> {
    check_rows(&[(
        "single",
        "x: number",
        ("x > 5", "x >= 5"),
        "  expect(pick(5)).toBe(\"a\");",
        "exposed",
    )])
}

#[test]
fn a_join_spelled_only_in_a_comment_is_a_single_clause() -> Result<(), String> {
    check_rows(&[(
        "commented-join",
        "x: number",
        ("x > 5 /* && */", "x >= 5 /* && */"),
        "  expect(pick(5)).toBe(\"a\");",
        "exposed",
    )])
}

#[test]
fn a_default_parameter_reads_the_passed_argument() -> Result<(), String> {
    let params = "x: number, enabled: boolean = true";
    check_rows(&[
        (
            "default-passed-true",
            params,
            AND_EDIT,
            "  expect(pick(5, true)).toBe(\"a\");",
            "exposed",
        ),
        (
            "default-passed-false",
            params,
            AND_EDIT,
            "  expect(pick(5, false)).toBe(\"b\");",
            "weakly_exposed",
        ),
        (
            "default-missing",
            params,
            AND_EDIT,
            "  expect(pick(5)).toBe(\"a\");",
            "exposed",
        ),
    ])
}

#[test]
fn a_comparison_clause_is_evaluated_from_literal_arguments() -> Result<(), String> {
    let params = "x: number, y: number";
    let edit = ("x > 5 && y > 0", "x >= 5 && y > 0");
    check_rows(&[
        (
            "compare-holds",
            params,
            edit,
            "  expect(pick(5, 1)).toBe(\"a\");",
            "exposed",
        ),
        (
            "compare-fails",
            params,
            edit,
            "  expect(pick(5, -1)).toBe(\"b\");",
            "weakly_exposed",
        ),
    ])
}

#[test]
fn another_clause_the_witness_cannot_read_is_decided_by_running_both_versions() -> Result<(), String>
{
    // `pick(5, ...)` returns "b" with the old comparison and "a" with the new
    // one in both rows (#21049).
    check_rows(&[
        (
            "non-literal-argument",
            AND_PARAMS,
            AND_EDIT,
            "  const flag = true;\n  expect(pick(5, flag)).toBe(\"a\");",
            "exposed",
        ),
        (
            "mixed-and-or",
            "x: number, a: boolean, force: boolean",
            ("x > 5 && a || force", "x >= 5 && a || force"),
            "  expect(pick(5, true, false)).toBe(\"a\");",
            "exposed",
        ),
    ])
}
