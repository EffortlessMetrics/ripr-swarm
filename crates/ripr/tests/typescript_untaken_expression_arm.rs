//! An exact assertion that never sees the changed part of an expression.
//!
//! - #20697: an edit inside `version ? ` v${version}` : ""` runs only when
//!   `version` is truthy. When no related call makes it so, the edit is never
//!   evaluated, whatever the assertions are.
//! - #20696: a changed `return` under `if (n === 0)` is entered by
//!   `label(0)`, but that call is only checked for truthiness; the exact
//!   assertion observes `label(5)`.
//! - #20695: a literal inline snapshot of `label(0).length` compares the same
//!   collapsed value `toBe(4)` does.
//!
//! Vitest outcomes of the old test on the new code are in the comments. Every
//! case runs `ripr check`, the production path.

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

/// The classification of one finding and its whole JSON text.
struct OwnerFinding {
    class: String,
    text: String,
}

/// Writes `files` plus a diff that changes line `line` of `owner_file` from
/// `old` to its current text, runs the check, and returns the finding whose
/// owner ends with `owner_name`.
fn owner_finding(
    label: &str,
    files: &[(&str, &str)],
    owner_file: &str,
    (line, old): (usize, &str),
    owner_name: &str,
) -> Result<OwnerFinding, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-untaken-arm-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    let mut owner_source = None;
    for (path, contents) in files {
        write_file(root, path, contents)?;
        if *path == owner_file {
            owner_source = Some(*contents);
        }
    }
    let owner_source = owner_source.ok_or_else(|| format!("{label}: no owner file"))?;
    let lines: Vec<&str> = owner_source.lines().collect();
    let new = lines
        .get(line - 1)
        .ok_or_else(|| format!("{label}: owner file has no line {line}"))?;
    let mut body = String::new();
    for (index, text) in lines.iter().enumerate() {
        if index + 1 == line {
            body.push_str(&format!("-{old}\n+{new}\n"));
        } else {
            body.push_str(&format!(" {text}\n"));
        }
    }
    let count = lines.len();
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{owner_file} b/{owner_file}\n--- a/{owner_file}\n+++ b/{owner_file}\n@@ -1,{count} +1,{count} @@\n{body}"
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
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "{label}: check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{label}: no findings array"))?;
    let finding = findings
        .iter()
        .find(|finding| {
            finding["probe"]["owner"]
                .as_str()
                .is_some_and(|owner| owner.ends_with(owner_name))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `{owner_name}` in {findings:?}"))?;
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("{label}: finding has no classification"))?
        .to_string();
    Ok(OwnerFinding {
        class,
        text: finding.to_string(),
    })
}

/// `ripr check` on `src/lib.ts` whose line `line` changed from `old`, with
/// one Vitest case per entry of `cases`.
fn finding_for(
    label: &str,
    source: &str,
    (line, old): (usize, &str),
    cases: &[&str],
) -> Result<OwnerFinding, String> {
    let mut test =
        String::from("import { expect, it } from 'vitest';\nimport { f } from '../src/lib';\n");
    for (index, case) in cases.iter().enumerate() {
        test.push_str(&format!("it('case {index}', () => {{\n  {case}\n}});\n"));
    }
    owner_finding(
        label,
        &[("src/lib.ts", source), ("tests/lib.test.ts", &test)],
        "src/lib.ts",
        (line, old),
        "f",
    )
}

const BANNER: &str = "export function f(name: string, version?: string): string {\n  const lines: string[] = [];\n  lines.push(`${name}${version ? ` version ${version}` : \"\"}`);\n  return lines.join(\"\\n\");\n}\n";
const BANNER_OLD: (usize, &str) = (
    3,
    "  lines.push(`${name}${version ? ` v${version}` : \"\"}`);",
);

#[test]
fn an_edit_in_an_arm_no_call_takes_is_not_observed() -> Result<(), String> {
    // Every row passes on the new code.
    let ternary = "export function f(a: number, b?: string) {\n  return b ? \"y\" : \"z\";\n}\n";
    let nested = "export function f(a: number, b?: string) {\n  return a > 5 ? (b ? \"w\" : \"y\") : \"z\";\n}\n";
    let or = "export function f(a: number, b?: string) {\n  return b || \"none\";\n}\n";
    let and = "export function f(a: number, b?: string) {\n  return a + (b && \"y\" || \"\");\n}\n";
    let multi_line =
        "export function f(a: number, b?: string) {\n  return b\n    ? \"y\"\n    : \"z\";\n}\n";
    let rows: &[(&str, &str, (usize, &str), &str)] = &[
        (
            "issue",
            BANNER,
            BANNER_OLD,
            "expect(f('app')).toMatchInlineSnapshot(`\"app\"`);",
        ),
        (
            "undefined",
            BANNER,
            BANNER_OLD,
            "expect(f('app', undefined)).toBe('app');",
        ),
        (
            "ternary",
            ternary,
            (2, "  return b ? \"x\" : \"z\";"),
            "expect(f(1)).toBe('z');",
        ),
        (
            "nested",
            nested,
            (2, "  return a > 5 ? (b ? \"x\" : \"y\") : \"z\";"),
            "expect(f(9)).toBe('y');",
        ),
        (
            "or",
            or,
            (2, "  return b || \"dflt\";"),
            "expect(f(1, 'q')).toBe('q');",
        ),
        (
            "and",
            and,
            (2, "  return a + (b && \"x\" || \"\");"),
            "expect(f(1)).toBe('1');",
        ),
        (
            "multi-line",
            multi_line,
            (3, "    ? \"x\""),
            "expect(f(1)).toBe('z');",
        ),
    ];
    for (label, source, old, case) in rows {
        let finding = finding_for(label, source, *old, &[case])?;
        assert_ne!(
            finding.class, "exposed",
            "{label}: no call takes the changed arm: {}",
            finding.text
        );
        assert!(
            finding.text.contains("No related test call enters")
                || finding.text.contains("no related test call makes it so"),
            "{label}: the finding names the arm: {}",
            finding.text
        );
    }
    Ok(())
}

/// A label, the new source, the old line with its number, and the test cases.
type Row<'a> = (&'a str, &'a str, (usize, &'a str), &'a [&'a str]);

#[test]
fn an_arm_some_call_takes_keeps_its_credit() -> Result<(), String> {
    // Every row fails on the new code.
    let ternary = "export function f(a: number, b?: string) {\n  return b ? \"y\" : \"z\";\n}\n";
    let old = (2, "  return b ? \"x\" : \"z\";");
    let fallback = "export function f(a: number, b?: string) {\n  return b || \"none\";\n}\n";
    let defaulted = "export function f(a: number, b = \"k\") {\n  return b ? \"y\" : \"z\";\n}\n";
    let rewritten = "export function f(a: number, b?: string) {\n  b = \"k\";\n  return b ? \"y\" : \"z\";\n}\n";
    let shadowed = "export function f(a: number, b?: string) {\n  return [1].map((b) => b ? \"y\" : \"z\")[0];\n}\n";
    let rows: &[Row<'_>] = &[
        ("taken", ternary, old, &["expect(f(1, 'q')).toBe('x');"]),
        (
            "one-of-two",
            ternary,
            old,
            &["expect(f(1)).toBe('z');", "expect(f(1, 'q')).toBe('x');"],
        ),
        (
            "or-taken",
            fallback,
            (2, "  return b || \"dflt\";"),
            &["expect(f(1)).toBe('dflt');"],
        ),
        ("default", defaulted, old, &["expect(f(1)).toBe('x');"]),
        (
            "rewritten",
            rewritten,
            (3, "  return b ? \"x\" : \"z\";"),
            &["expect(f(1)).toBe('x');"],
        ),
        (
            "nested-parameter",
            shadowed,
            (2, "  return [1].map((b) => b ? \"x\" : \"z\")[0];"),
            &["expect(f(1)).toBe('x');"],
        ),
    ];
    for (label, source, old, cases) in rows {
        let finding = finding_for(label, source, *old, cases)?;
        // Some of these read weak for another reason; none may claim that the
        // changed arm never runs.
        assert_ne!(
            finding.class, "reachable_unrevealed",
            "{label}: {}",
            finding.text
        );
        assert!(
            !finding.text.contains("no related test call makes it so"),
            "{label}: {}",
            finding.text
        );
        if *label == "or-taken" {
            assert_eq!(finding.class, "exposed", "{label}: {}", finding.text);
        }
    }
    Ok(())
}

const LABEL: &str = "export function f(n: number): string {\n  if (n < 0) {\n    return \"neg\";\n  }\n  if (n === 0) {\n    return \"none\";\n  }\n  return \"pos:\" + n;\n}\n";
const LABEL_OLD: (usize, &str) = (6, "    return \"zero\";");
const EXACT_ELSEWHERE: &str = "expect(f(5)).toBe('pos:5');";

#[test]
fn an_exact_assertion_on_another_call_does_not_credit_the_return() -> Result<(), String> {
    // Every row passes on the new code.
    let rows: &[(&str, &[&str])] = &[
        ("truthy", &[EXACT_ELSEWHERE, "expect(f(0)).toBeTruthy();"]),
        (
            "same-test",
            &["expect(f(5)).toBe('pos:5'); expect(f(0)).toBeTruthy();"],
        ),
        (
            "snapshot",
            &[
                "expect(f(5)).toMatchInlineSnapshot(`\"pos:5\"`);",
                "expect(f(0)).toBeTruthy();",
            ],
        ),
        (
            "local",
            &[
                "const r = f(5); expect(r).toBe('pos:5');",
                "expect(f(0)).toBeDefined();",
            ],
        ),
        ("length", &[EXACT_ELSEWHERE, "expect(f(0).length).toBe(4);"]),
    ];
    for (label, cases) in rows {
        let finding = finding_for(label, LABEL, LABEL_OLD, cases)?;
        // The class of `expect(f(0)).toBeTruthy()` alone.
        assert_eq!(
            finding.class, "infection_unknown",
            "{label}: {}",
            finding.text
        );
        assert!(
            finding
                .text
                .contains("every exact assertion observes a call where it does not"),
            "{label}: {}",
            finding.text
        );
    }
    Ok(())
}

#[test]
fn an_exact_assertion_on_the_entering_call_keeps_its_credit() -> Result<(), String> {
    // Every row fails on the new code.
    let rows: &[(&str, &[&str])] = &[
        ("direct", &[EXACT_ELSEWHERE, "expect(f(0)).toBe('zero');"]),
        (
            "local",
            &[EXACT_ELSEWHERE, "const r = f(0); expect(r).toBe('zero');"],
        ),
        // ripr cannot read the input, so it does not withdraw.
        (
            "loop",
            &[
                EXACT_ELSEWHERE,
                "for (const n of [0]) { expect(f(n)).toBe('zero'); }",
            ],
        ),
    ];
    for (label, cases) in rows {
        let finding = finding_for(label, LABEL, LABEL_OLD, cases)?;
        assert_eq!(finding.class, "exposed", "{label}: {}", finding.text);
    }
    Ok(())
}

#[test]
fn an_inline_snapshot_of_a_collapsed_value_reads_as_to_be_does() -> Result<(), String> {
    // Every row passes on the new code: `"zero"` and `"none"` agree on it.
    let rows = [
        ("length", "f(0).length", "4"),
        ("includes", "f(0).includes('e')", "true"),
        ("boolean", "Boolean(f(0))", "true"),
        ("not-not", "!!f(0)", "true"),
        ("greater", "f(0).length > 2", "true"),
    ];
    for (label, actual, value) in rows {
        let snapshot = finding_for(
            label,
            LABEL,
            LABEL_OLD,
            &[&format!(
                "expect({actual}).toMatchInlineSnapshot(`{value}`);"
            )],
        )?;
        let exact = finding_for(
            label,
            LABEL,
            LABEL_OLD,
            &[&format!("expect({actual}).toBe({value});")],
        )?;
        assert_ne!(snapshot.class, "exposed", "{label}: {}", snapshot.text);
        assert_eq!(snapshot.class, exact.class, "{label}: {}", snapshot.text);
    }
    let whole = finding_for(
        "whole",
        LABEL,
        LABEL_OLD,
        &["expect(f(0)).toMatchInlineSnapshot(`\"zero\"`);"],
    )?;
    assert_eq!(whole.class, "exposed", "{}", whole.text);
    Ok(())
}
