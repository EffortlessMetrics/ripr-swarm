//! A condition the change replaces with `true` or `false` (#13726).
//!
//! `typeof value === "string" ? value : JSON.stringify(value)` becoming
//! `true ? value : JSON.stringify(value)` can differ only for an input
//! on which the condition was the other value. An exact assertion on any
//! other input passes on both versions, so the finding reads `exposed` only
//! when a related test's literal call makes the old and the new returned
//! expression differ. Every case runs `ripr check`, the production path, and
//! the credited case has a withheld twin that differs only in its arguments.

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

/// The classification of the owner's finding and its whole JSON text.
struct OwnerFinding {
    class: String,
    text: String,
}

/// Writes `owner` (the new side) as `src/lib.ts` and `test` as
/// `tests/lib.test.ts`, plus a diff that changes line `line` from `old` to
/// its current text, runs the check, and returns the finding for `name`.
fn owner_finding(
    label: &str,
    owner: &str,
    (line, old): (usize, &str),
    name: &str,
    test: &str,
) -> Result<OwnerFinding, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-collapsed-condition-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/lib.ts", owner)?;
    write_file(root, "tests/lib.test.ts", test)?;
    let lines: Vec<&str> = owner.lines().collect();
    let new = lines
        .get(line - 1)
        .ok_or_else(|| format!("{label}: owner file has no line {line}"))?;
    if *new == old {
        return Err(format!("{label}: line {line} is unchanged"));
    }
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
            "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -1,{count} +1,{count} @@\n{body}"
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
                .is_some_and(|owner| owner.ends_with(&format!("::{name}")))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `{name}` in {findings:?}"))?;
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("{label}: finding has no classification"))?
        .to_string();
    Ok(OwnerFinding {
        class,
        text: finding.to_string(),
    })
}

const LIMITATION: &str = "with `true`, so behavior can differ only for an input on which";
const AGREEING_LITERAL_INPUTS: &str =
    "literal inputs give the old and the changed code the same value";

#[test]
fn the_issue_shape_reads_weak_and_names_the_condition() -> Result<(), String> {
    // The ufo shape (#13726) on a side-effect seam, which main read
    // `exposed`: the only tested value is a string, so the `JSON.stringify`
    // side never runs on either version.
    let owner = "export function collect(values: unknown[], out: string[]): void {\n  for (const value of values) {\n    out.push(true ? String(value) : JSON.stringify(value));\n  }\n}\n";
    let old = "    out.push(typeof value === \"string\" ? String(value) : JSON.stringify(value));";
    let test = |argument: &str, expected: &str| {
        format!(
            "import {{ expect, test }} from 'vitest';\nimport {{ collect }} from '../src/lib';\ntest('case', () => {{\n  const out: string[] = [];\n  collect([{argument}], out);\n  expect(out).toEqual([{expected}]);\n}});\n"
        )
    };
    let found = owner_finding("issue", owner, (3, old), "collect", &test("'a'", "'a'"))?;
    if found.class == "exposed" {
        return Err(format!(
            "the collapsed condition kept its credit: {}",
            found.text
        ));
    }
    for needle in [
        LIMITATION,
        "Add a case whose input makes `typeof value === \\\"string\\\"` false and whose expected result differs between the two branches",
    ] {
        if !found.text.contains(needle) {
            return Err(format!("missing `{needle}` in {}", found.text));
        }
    }
    // Control: the same seam with an edit that is not a collapsed condition
    // keeps the credit main gives it.
    let control = owner_finding(
        "control",
        "export function collect(values: unknown[], out: string[]): void {\n  for (const value of values) {\n    out.push(typeof value === \"string\" ? value.trim() : JSON.stringify(value));\n  }\n}\n",
        (3, old),
        "collect",
        &test("' a'", "'a'"),
    )?;
    if control.class != "exposed" || control.text.contains(LIMITATION) {
        return Err(format!(
            "the non-collapsed control lost its credit: {}",
            control.text
        ));
    }
    Ok(())
}

#[test]
fn a_collapsed_condition_keeps_credit_only_with_a_deciding_literal_input() -> Result<(), String> {
    let owner = "export function bonus(flag: boolean, n: number): number {\n  return n + (true && n > 2 ? 1 : 0);\n}\n";
    let old = (2, "  return n + (flag && n > 2 ? 1 : 0);");
    let test = |call: &str, expected: &str| {
        format!(
            "import {{ expect, test }} from 'vitest';\nimport {{ bonus }} from '../src/lib';\ntest('case', () => {{\n  expect({call}).toBe({expected});\n}});\n"
        )
    };
    // `bonus(false, 5)` is 5 before and 6 after: the input decides `flag`.
    let deciding = owner_finding(
        "deciding",
        owner,
        old,
        "bonus",
        &test("bonus(false, 5)", "5"),
    )?;
    if deciding.class != "exposed" || deciding.text.contains(LIMITATION) {
        return Err(format!("deciding input lost its credit: {}", deciding.text));
    }
    // `bonus(true, 5)` is 6 on both versions.
    let undecided = owner_finding(
        "undecided",
        owner,
        old,
        "bonus",
        &test("bonus(true, 5)", "6"),
    )?;
    // The #17985 literal-input rule (#18233) reads the same agreeing call
    // and may give the reason first; either limitation is honest here.
    if undecided.class != "weakly_exposed"
        || !(undecided.text.contains(LIMITATION)
            || undecided.text.contains(AGREEING_LITERAL_INPUTS))
    {
        return Err(format!(
            "undecided input kept its credit: {}",
            undecided.text
        ));
    }
    Ok(())
}

#[test]
fn a_logical_operand_in_a_value_position_keeps_its_credit() -> Result<(), String> {
    // #18632 review: `name || fallback.label` returns the operand's value,
    // so `name || true` changes the result for `label('', { label: 'x' })`
    // ('x' before, `true` after). The test notices; the finding stays
    // `exposed` and carries no collapsed-condition guidance.
    for (label, owner, old, name, test) in [
        (
            "value-or",
            "export function label(name: string, fallback: { label: string }): string | boolean {\n  return name || true;\n}\n",
            "  return name || fallback.label;",
            "label",
            "import { expect, test } from 'vitest';\nimport { label } from '../src/lib';\ntest('falls back', () => {\n  expect(label('', { label: 'x' })).toBe('x');\n});\n",
        ),
        (
            "value-and",
            "export function getName(user: { name: string }): string | boolean {\n  return user && true;\n}\n",
            "  return user && user.name;",
            "getName",
            "import { expect, test } from 'vitest';\nimport { getName } from '../src/lib';\ntest('name', () => {\n  expect(getName({ name: 'bob' })).toBe('bob');\n});\n",
        ),
    ] {
        let found = owner_finding(label, owner, (2, old), name, test)?;
        if found.class != "exposed" || found.text.contains("replaces the condition") {
            return Err(format!(
                "{label}: a value-position operand was read as a condition: {}",
                found.text
            ));
        }
    }
    Ok(())
}

#[test]
fn a_condition_with_a_side_effect_keeps_its_credit() -> Result<(), String> {
    // #18632 review: `++count ? String(count) : ...` becoming
    // `true ? String(count) : ...` pushes "1" before and "0" after for one
    // value, though the condition is truthy on both versions. The exact
    // assertion notices, so the finding keeps the credit main gives it and
    // carries no collapsed-condition guidance.
    let owner = "export function collect(values: unknown[], out: string[]): void {\n  let count = 0;\n  for (const value of values) {\n    out.push(true ? String(count) : String(value));\n  }\n}\n";
    let test = "import { expect, test } from 'vitest';\nimport { collect } from '../src/lib';\ntest('case', () => {\n  const out: string[] = [];\n  collect(['a'], out);\n  expect(out).toEqual(['1']);\n});\n";
    for (label, condition) in [("increment", "++count"), ("compound", "(count += 1)")] {
        let old = format!("    out.push({condition} ? String(count) : String(value));");
        let found = owner_finding(label, owner, (4, &old), "collect", test)?;
        if found.class != "exposed" || found.text.contains("replaces the condition") {
            return Err(format!(
                "a side-effecting condition {condition} was read as collapsed: {}",
                found.text
            ));
        }
    }
    Ok(())
}
