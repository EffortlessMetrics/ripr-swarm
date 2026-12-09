//! An added (or dropped) additive term needs a witnessing call that reaches
//! the changed line (#18186, RIPR-SPEC-0248 rule 1).
//!
//! `if (n === 5) { return x; } return x + n + n;` against `... x + n;`: the
//! call `wrap(1, 5)` folds `n` to 5, yet it takes the early return, so the
//! changed line never runs and an exact assertion passes on both versions.
//! Every case runs `ripr check`, the production path; every credited case has
//! a withheld twin that differs only in the tested arguments.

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
        "ripr-ts-early-exit-term-{label}-{}-{}",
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

fn test_file(call: &str, expected: &str) -> String {
    format!(
        "import {{ expect, test }} from 'vitest';\nimport {{ wrap }} from '../src/lib';\ntest('case', () => {{\n  expect({call}).toBe({expected});\n}});\n"
    )
}

const LIMITATION: &str = "may leave through a `return` or `throw` before the changed line";

/// `owner` is the new side; the old side drops the `+ n` term of its last
/// `return`. Returns the class and whether the early-exit limitation shows.
fn classify(
    label: &str,
    guard: &str,
    call: &str,
    expected: &str,
) -> Result<(String, bool), String> {
    let owner = format!(
        "export function wrap(x: number, n: number): number {{\n{guard}\n  return x + n + n;\n}}\n"
    );
    let line = guard.lines().count() + 2;
    let found = owner_finding(
        label,
        &owner,
        (line, "  return x + n;"),
        "wrap",
        &test_file(call, expected),
    )?;
    let limited = found.text.contains(LIMITATION);
    Ok((found.class, limited))
}

fn assert_class(
    label: &str,
    guard: &str,
    call: &str,
    expected: &str,
    class: &str,
) -> Result<(), String> {
    let (got, limited) = classify(label, guard, call, expected)?;
    if got != class || limited != (class == "weakly_exposed") {
        return Err(format!(
            "{label}: expected {class}, got {got} (early-exit limitation shown: {limited})"
        ));
    }
    Ok(())
}

#[test]
fn a_witnessing_call_that_takes_the_early_return_is_no_witness() -> Result<(), String> {
    for (label, guard) in [
        ("braced", "  if (n === 5) { return x; }"),
        ("braceless", "  if (n === 5) return x;"),
        ("multi-line", "  if (n === 5) {\n    return x;\n  }"),
        ("head-line", "  if (n === 5)\n    return x;"),
        ("throw", "  if (n === 5) throw new Error('five');"),
        (
            "second-exit",
            "  if (n === 9) { return 0; }\n  if (n === 5) { return x; }",
        ),
    ] {
        // `wrap(1, 5)` is 1 on both versions: the changed line never runs.
        assert_class(label, guard, "wrap(1, 5)", "1", "weakly_exposed")?;
    }
    Ok(())
}

#[test]
fn a_witnessing_call_that_passes_the_early_return_keeps_credit() -> Result<(), String> {
    for (label, guard) in [
        ("braced", "  if (n === 5) { return x; }"),
        ("braceless", "  if (n === 5) return x;"),
        ("multi-line", "  if (n === 5) {\n    return x;\n  }"),
        ("throw", "  if (n === 5) throw new Error('five');"),
        (
            "second-exit",
            "  if (n === 9) { return 0; }\n  if (n === 5) { return x; }",
        ),
        // `x` is 1, so the `x > 100` exit is provably not taken.
        ("other-parameter", "  if (x > 100) { return x; }"),
    ] {
        // `wrap(1, 2)` is 3 before and 5 after.
        assert_class(label, guard, "wrap(1, 2)", "5", "exposed")?;
    }
    Ok(())
}

#[test]
fn an_exit_the_reader_cannot_bound_is_no_witness() -> Result<(), String> {
    for (label, guard) in [
        // `x` is 1, so the `x === 1` exit is taken.
        ("taken-on-other-parameter", "  if (x === 1) { return x; }"),
        (
            "chain",
            "  if (n === 5) { return x; } else if (n === 6) { return x; }",
        ),
        ("loop", "  for (const k of [x]) { return k; }"),
    ] {
        assert_class(label, guard, "wrap(1, 2)", "5", "weakly_exposed")?;
    }
    Ok(())
}
