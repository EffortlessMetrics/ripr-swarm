//! A comparison with a computed operand is judged by running both versions,
//! also in a function on one line (#22299).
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
    // The test is part of the change: it need not have passed before.
    let test = format!(
        "import {{ expect, it }} from 'vitest';\nimport {{ ok }} from '../src/m';\nit('reads', () => {{\n  expect(ok({arguments})).toBe({expected});\n}});\n"
    );
    let added: String = test.lines().map(|line| format!("+{line}\n")).collect();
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
    write_file(root, "tests/m.test.ts", &test)?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,{count} +1,{count} @@\n{hunk}diff --git a/tests/m.test.ts b/tests/m.test.ts\nnew file mode 100644\n--- /dev/null\n+++ b/tests/m.test.ts\n@@ -0,0 +1,5 @@\n{added}"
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

/// No argument spells the boundary of these comparisons.
#[test]
fn a_computed_comparison_in_a_guard_is_judged_by_running_both_versions() -> Result<(), String> {
    for (before, old, new, near, far) in [
        (
            "",
            "n * 2 > 50",
            "n * 2 >= 50",
            ("25, 0", "1"),
            ("15, 0", "2"),
        ),
        (
            "",
            "n + m > 50",
            "n + m >= 50",
            ("25, 25", "1"),
            ("50, 1", "1"),
        ),
        ("", "n > m + 1", "n >= m + 1", ("5, 4", "1"), ("4, 4", "2")),
        (
            "",
            "n % 2 === 0",
            "n % 3 === 0",
            ("9, 0", "1"),
            ("6, 0", "1"),
        ),
        ("", "n > 50", "n > 40", ("45, 0", "1"), ("60, 0", "1")),
        (
            "const d = n * 2;",
            "d > 50",
            "d >= 50",
            ("25, 0", "1"),
            ("15, 0", "2"),
        ),
        // The guard above answers first.
        (
            "if (n === 25) return 2;",
            "n * 2 > 50",
            "n * 2 >= 50",
            ("25, 0", "2"),
            ("15, 0", "2"),
        ),
    ] {
        let source = |condition: &str| {
            format!(
                "export function ok(n: number, m: number): number {{\n  {before}\n  if ({condition}) {{\n    return 1;\n  }}\n  return 2;\n}}\n"
            )
        };
        let hidden = before.starts_with("if");
        for ((arguments, expected), credited) in [(near, !hidden), (far, false)] {
            assert_eq!(
                class(&source(old), &source(new), arguments, expected)?,
                if credited {
                    "exposed"
                } else {
                    "weakly_exposed"
                },
                "{new} at {arguments} after `{before}`"
            );
        }
    }
    Ok(())
}
