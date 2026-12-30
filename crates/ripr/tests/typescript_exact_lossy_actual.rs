//! An exact assertion on a lossy projection of the owner call (#18185).
//!
//! `assert.strictEqual(score(1) > 0, true)` names the owner call, but the
//! comparison is `true` for the old and the new result, so the test passes on
//! both versions. An exact assertion whose every owner reference sits in such a
//! collapsing projection reads weak; a lossless projection (`String(f(1))`,
//! `f(1) === 3`, `f(1) * 10`) still tells the versions apart and keeps exact
//! credit. Every case runs `ripr check`, the production path.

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
    class_of_owner(label, assertion, "n + 1", "n + 2")
}

/// [`class_of`] for an owner whose return expression moves `old` to `new`.
fn class_of_owner(label: &str, assertion: &str, old: &str, new: &str) -> Result<String, String> {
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
        &format!("export function score(n: number): number {{\n  return {new};\n}}\n"),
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
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,3 +1,3 @@\n export function score(n: number): number {{\n-  return {old};\n+  return {new};\n }}\n"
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
            // RIPR-SPEC-0243 rule 9b (#19028): a holding inequality rules out
            // one value and passes for every other, although here the old
            // result happens to be the excluded one.
            ("neq", "assert.strictEqual(score(1) !== 2, true);"),
            ("negation", "assert.strictEqual(!score(1), false);"),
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

/// Review of #18386: each of these maps `n + 1` and `n + 2` to different
/// values, so the assertion discriminates and must not read weak (a weak
/// reading would hand out a repair packet for a test that already holds the
/// discriminator).
#[test]
fn a_lossless_projection_keeps_exact_credit() -> Result<(), String> {
    assert_class(
        &[
            // `2 % 2` is 0 and `3 % 2` is 1: a lossy operator, but not here (#21049).
            ("modulo", "assert.strictEqual(score(1) % 2, 0);"),
            ("string", "assert.strictEqual(String(score(1)), '3');"),
            ("number", "assert.strictEqual(Number(score(1)), 3);"),
            ("eq", "assert.strictEqual(score(1) === 3, true);"),
            ("times", "assert.strictEqual(score(1) * 10, 30);"),
            ("plus", "assert.strictEqual(score(1) + 0, 3);"),
            ("to-string", "assert.strictEqual(score(1).toString(), '3');"),
            (
                "char-index",
                "assert.strictEqual(String(score(1))[0], '3');",
            ),
            (
                "char-at",
                "assert.strictEqual(String(score(1)).charAt(0), '3');",
            ),
            (
                "alias-eq",
                "const ok = score(1) === 3; assert.strictEqual(ok, true);",
            ),
            (
                "typeof-guard",
                "assert.strictEqual(typeof score === 'function' ? score(1) : 0, 3);",
            ),
        ],
        "exposed",
    )
}

/// Multi-line initializers (reviewer repro): the statement runs past the
/// first newline, so the projection is still seen.
#[test]
fn a_multi_line_projection_initializer_is_no_owner_alias() -> Result<(), String> {
    assert_class(
        &[
            (
                "ml-gt",
                "const ok = score(1)\n    > 0; assert.strictEqual(ok, true);",
            ),
            (
                "ml-paren",
                "const ok = (score(1)\n > 0); assert.strictEqual(ok, true);",
            ),
            (
                "ml-sign",
                "const s = Math.sign(\n  score(1)); assert.strictEqual(s, 1);",
            ),
        ],
        "weakly_exposed",
    )
}

/// `.length` of an owner whose edit may keep the length (a literal swap, a
/// padded string) is no witness, however it is spelled. A one-hop alias
/// (`const n = score(1).length`) carries no changed-line context and keeps the
/// prior reading; same-length literal swaps are #17980's subject.
#[test]
fn a_property_read_that_the_edit_keeps_is_no_witness() -> Result<(), String> {
    let rows = [
        (
            "len-str",
            "assert.strictEqual(score(1).length, 2);",
            "'ab'",
            "'cd'",
        ),
        (
            "len-arr",
            "assert.strictEqual(score(1).length, 2);",
            "[1, 2]",
            "[3, 4]",
        ),
        (
            "len-opt",
            "assert.strictEqual(score(1)?.length, 2);",
            "'ab'",
            "'cd'",
        ),
        (
            "len-bang",
            "assert.strictEqual(score(1)!.length, 2);",
            "'ab'",
            "'cd'",
        ),
        (
            "len-padded",
            "assert.strictEqual(score(1).length, 2);",
            "String(n).padStart(2)",
            "String(n + 1).padStart(2)",
        ),
    ];
    let exposed: Vec<&str> = rows
        .iter()
        .filter(|(label, assertion, old, new)| {
            class_of_owner(label, assertion, old, new).map_or(true, |class| class == "exposed")
        })
        .map(|(label, ..)| *label)
        .collect();
    if exposed.is_empty() {
        Ok(())
    } else {
        Err(format!("read exposed or failed: {exposed:?}"))
    }
}

#[test]
fn a_changed_field_read_keeps_exact_credit() -> Result<(), String> {
    let class = class_of_owner(
        "field",
        "assert.strictEqual(score(1).retries, 2);",
        "{ retries: 1 }",
        "{ retries: 2 }",
    )?;
    if class == "exposed" {
        Ok(())
    } else {
        Err(format!("expected exposed, got {class}"))
    }
}

/// Review of #18797: the one-hop alias must stay refused when its initializer
/// names a changed token of the changed line (`total` in `return total + 2`),
/// which every `n + 1` row above leaves empty.
#[test]
fn a_collapsing_alias_naming_a_changed_token_reads_weak() -> Result<(), String> {
    let weak = class_of_owner(
        "alias-token",
        "const total = 5;\n  const ok = score(total) > 0;\n  assert.strictEqual(ok, true);",
        "total + 1",
        "total + 2",
    )?;
    let control = class_of_owner(
        "alias-token-value",
        "const total = 5;\n  const v = score(total);\n  assert.strictEqual(v, 7);",
        "total + 1",
        "total + 2",
    )?;
    if weak == "weakly_exposed" && control == "exposed" {
        Ok(())
    } else {
        Err(format!(
            "collapsing alias: expected weakly_exposed, got {weak}; value alias: expected exposed, got {control}"
        ))
    }
}
