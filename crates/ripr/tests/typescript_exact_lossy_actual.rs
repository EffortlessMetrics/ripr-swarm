//! An exact assertion on a lossy projection of the owner call (#18185).
//!
//! `assert.strictEqual(score(1) > 0, true)` names the owner call, but the
//! comparison is `true` for the old and the new result, so the test passes on
//! both versions. An exact assertion earns exact credit only when its actual
//! expression is the owner value itself (behind `await`, parentheses, a
//! non-null `!` or `as T`); any other expression around the call reads weak.
//! Every case runs `ripr check`, the production path.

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

/// The class of the `score` finding when `n + 1` becomes `n + 2` and the
/// node:test file holds `assertion`.
fn class_of(label: &str, assertion: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-exact-lossy-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "src/m.ts",
        "export function score(n: number): number {\n  return n + 2;\n}\n",
    )?;
    write_file(
        root,
        "tests/m.test.ts",
        &format!(
            "import assert from 'node:assert';\nimport {{ test }} from 'node:test';\nimport {{ score }} from '../src/m';\n\ntest('t', async () => {{\n  {assertion}\n}});\n"
        ),
    )?;
    write_file(
        root,
        "change.diff",
        "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,3 +1,3 @@\n export function score(n: number): number {\n-  return n + 1;\n+  return n + 2;\n }\n",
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
    report["findings"]
        .as_array()
        .and_then(|findings| {
            findings.iter().find(|finding| {
                finding["probe"]["owner"]
                    .as_str()
                    .is_some_and(|owner| owner.ends_with("::score"))
            })
        })
        .and_then(|finding| finding["classification"].as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("{label}: no finding for `score`"))
}

fn assert_class(rows: &[(&str, &str)], expected: &str) -> Result<(), String> {
    let misses: Vec<String> = rows
        .iter()
        .filter_map(|(label, assertion)| match class_of(label, assertion) {
            Ok(class) if class == expected => None,
            Ok(class) => Some(format!("{label}: expected {expected}, got {class}")),
            Err(error) => Some(error),
        })
        .collect();
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}

#[test]
fn a_lossy_projection_of_the_owner_call_reads_weak() -> Result<(), String> {
    assert_class(
        &[
            ("gt", "assert.strictEqual(score(1) > 0, true);"),
            ("sign", "assert.strictEqual(Math.sign(score(1)), 1);"),
            ("strlen", "assert.strictEqual(String(score(1)).length, 1);"),
            ("modulo", "assert.strictEqual(score(1) % 2, 0);"),
            ("number", "assert.strictEqual(Number(score(1)), 2);"),
            ("negation", "assert.strictEqual(!score(1), false);"),
            ("index", "assert.strictEqual(String(score(1))[0], '2');"),
            (
                "includes",
                "assert.strictEqual([1, 2, 3].includes(score(1)), true);",
            ),
            (
                "alias-gt",
                "const ok = score(1) > 0; assert.strictEqual(ok, true);",
            ),
            (
                "alias-sign",
                "const s = Math.sign(score(1)); assert.strictEqual(s, 1);",
            ),
            (
                "awaited-gt",
                "assert.strictEqual((await score(1)) > 0, true);",
            ),
        ],
        "weakly_exposed",
    )
}

#[test]
fn the_owner_value_itself_keeps_exact_credit() -> Result<(), String> {
    assert_class(
        &[
            ("plain", "assert.strictEqual(score(1), 2);"),
            ("await", "assert.strictEqual(await score(1), 2);"),
            ("paren", "assert.strictEqual((score(1)), 2);"),
            ("non-null", "assert.strictEqual(score(1)!, 2);"),
            ("as", "assert.strictEqual(score(1) as number, 2);"),
            (
                "alias-value",
                "const v = score(1); assert.strictEqual(v, 2);",
            ),
            ("wrapped", "assert.strictEqual((score(1) as number)!, 2);"),
        ],
        "exposed",
    )
}
