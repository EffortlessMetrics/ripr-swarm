//! A function on one line that returns a comparison with a computed operand
//! reads like the same function over three lines (#22299).
//!
//! `ok(1, 9)` gives `true` for `value + 1 <= min` and for `value + 1 < min`,
//! so an exact assertion there earns nothing; `ok(8, 9)` tells the two apart.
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

/// The class of the one finding for `old` edited to `new`, with a test that
/// expects `ok(<arguments>)` to be `expected`.
fn class(old: &str, new: &str, arguments: &str, expected: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let label = format!("{new} with ({arguments})");
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-one-line-return-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let at = old
        .lines()
        .zip(new.lines())
        .position(|(old, new)| old != new)
        .ok_or_else(|| format!("{label}: no line changed"))?;
    let count = new.lines().count();
    let hunk: String = old
        .lines()
        .zip(new.lines())
        .enumerate()
        .map(|(index, (old, new))| match index == at {
            true => format!("-{old}\n+{new}\n"),
            false => format!(" {new}\n"),
        })
        .collect();
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/m.ts", new)?;
    write_file(
        root,
        "tests/m.test.ts",
        &format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ ok }} from '../src/m';\nit('reads', () => {{\n  expect(ok({arguments})).toBe({expected});\n}});\n"
        ),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,{count} +1,{count} @@\n{hunk}"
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
        .map_err(|error| format!("{label}: check output is not JSON: {error}"))?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => finding["classification"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("{label}: finding without a class")),
        other => Err(format!("{label}: expected one finding, got {other:?}")),
    }
}

/// One function in four layouts; `@` stands for the returned expression.
const LAYOUTS: [&str; 4] = [
    "export function ok(value: number, min: number) { return @; }\n",
    "export function ok(value: number, min: number): boolean { return @ }\n",
    "export const ok = (value: number, min: number) => { return @; };\n",
    "export function ok(value: number, min: number) {\n  return @;\n}\n",
];

#[test]
fn a_returned_comparison_is_credited_only_where_the_versions_differ() -> Result<(), String> {
    // Old and new expression, an input on which they agree with its result,
    // and one on which they differ with the new result.
    let edits = [
        (
            "value + 1 <= min",
            "value + 1 < min",
            ("1, 9", "true"),
            ("8, 9", "false"),
        ),
        (
            "Math.abs(value) <= min",
            "Math.abs(value) < min",
            ("1, 9", "true"),
            ("9, 9", "false"),
        ),
        (
            "value <= min - 1",
            "value < min - 1",
            ("1, 9", "true"),
            ("8, 9", "false"),
        ),
        (
            "value > min * 2",
            "value >= min * 2",
            ("1, 9", "false"),
            ("18, 9", "true"),
        ),
    ];
    for layout in LAYOUTS {
        for (old, new, (far, same), (near, result)) in edits {
            let (old, new) = (layout.replace('@', old), layout.replace('@', new));
            assert_eq!(
                class(&old, &new, far, same)?,
                "weakly_exposed",
                "{new} at {far}"
            );
            assert_eq!(
                class(&old, &new, near, result)?,
                "exposed",
                "{new} at {near}"
            );
        }
    }
    Ok(())
}

/// Code before the return on the same line may leave early or change what
/// the return reads, and a changed signature is no change of the return.
#[test]
fn a_body_that_does_more_than_return_earns_nothing_new() -> Result<(), String> {
    for layout in [
        "export function ok(value: number, min: number) { value = 0; return @; }\n",
        "export function ok(value: number, min: number) { if (min > 5) return false; return @; }\n",
        "export async function ok(value: number, min: number) { return @; }\n",
    ] {
        let old = layout.replace('@', "value + 1 <= min");
        let new = layout.replace('@', "value + 1 < min");
        assert_ne!(class(&old, &new, "8, 9", "false")?, "exposed", "{new}");
    }
    Ok(())
}
