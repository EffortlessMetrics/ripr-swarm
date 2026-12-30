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
    let assertion = format!("expect(ok({arguments})).toBe({expected});");
    class_of_test(old, new, &assertion)
}

/// As [`class`], for a test with `body`, which stands on one line.
fn class_of_test(old: &str, new: &str, body: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let label = format!("{new} with `{body}`");
    // The test is part of the change: it need not have passed before.
    let test = format!(
        "import {{ expect, it }} from 'vitest';\nimport {{ ok }} from '../src/m';\nit('reads', async () => {{\n  {body}\n}});\n"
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
const LAYOUTS: [&str; 6] = [
    "export function ok(value: number, min: number) { return @; }\n",
    "export function ok(value: number, min: number): boolean { return @ }\n",
    "export const ok = (value: number, min: number) => { return @; };\n",
    "export function ok(value: number, min: number) { return @; } // the limit\n",
    "export function ok(value: number, min: number) { return @; /* the limit */ }\n",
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

/// The two versions return different values for `ok(8, 9)`, and still no
/// assertion here passes on the changed code and fails on the old because of
/// the comparison.
#[test]
fn a_test_that_cannot_tell_the_versions_apart_earns_nothing() -> Result<(), String> {
    const FLAG: &str = "export function ok(value: number, min: number) { return @; }\n";
    const GUARD: &str = "export function ok(value: number, min: number) {\n  const near = value + 1;\n  if (@) {\n    return 7;\n  }\n  return value;\n}\n";
    for (layout, body) in [
        // No version returns the expected value, or only the old one does.
        (FLAG, "expect(ok(8, 9)).toBe('no');"),
        (GUARD, "expect(ok(8, 9)).toBe(999);"),
        (GUARD, "expect(ok(8, 9)).toBe(7);"),
        // The assertion may not run.
        (
            FLAG,
            "if (Math.random() < 2) return; expect(ok(8, 9)).toBe(false);",
        ),
        (
            GUARD,
            "if (Math.random() < 2) return; expect(ok(8, 9)).toBe(8);",
        ),
    ] {
        let (old, new) = match layout == FLAG {
            true => ("value + 1 <= min", "value + 1 < min"),
            false => ("near <= min", "near < min"),
        };
        let (old, new) = (layout.replace('@', old), layout.replace('@', new));
        assert_eq!(
            class_of_test(&old, &new, body)?,
            "weakly_exposed",
            "{new} with `{body}`"
        );
    }
    // The control: the same function and input, with the changed result.
    let (old, new) = (
        GUARD.replace('@', "near <= min"),
        GUARD.replace('@', "near < min"),
    );
    assert_eq!(class(&old, &new, "8, 9", "8")?, "exposed");
    Ok(())
}

/// A test can catch the second edit of the line and miss the comparison.
#[test]
fn a_line_with_a_second_edit_is_judged_as_a_whole() -> Result<(), String> {
    for (old, new, arguments, expected) in [
        (
            "return value + 1 >= min ? 120 : 0;",
            "return value + 1 > min ? 130 : 0;",
            "50, 9",
            "130",
        ),
        (
            "return value + 1 >= min ? 1 : 0;",
            "return value + 1 > min ? 1 : 5;",
            "1, 9",
            "5",
        ),
        (
            "if (value + 1 >= min) return 1; return 0;",
            "if (value + 1 > min) return 2; return 0;",
            "50, 9",
            "2",
        ),
        (
            "if (value + 1 >= min) { return 1; } return 0;",
            "if (value + 1 > min) { return 2; } return 0;",
            "50, 9",
            "2",
        ),
        (
            "if (value + 1 >= min && value !== 3) return 1; return 2;",
            "if (value + 1 > min && value !== 4) return 1; return 2;",
            "4, 1",
            "2",
        ),
        // Texts of one length: the code beside them is the same.
        (
            "if (value * 2 > min) { return 'a' < 'b'; } return 1;",
            "if (value * 2 >= min) { return 'c' < 'b'; } return 1;",
            "30, 50",
            "false",
        ),
        (
            "return value * 2 > min ? 'a' === 'a' : 1;",
            "return value * 2 >= min ? 'b' === 'a' : 1;",
            "30, 50",
            "false",
        ),
    ] {
        let source = |line: &str| {
            format!("export function ok(value: number, min: number) {{\n  {line}\n}}\n")
        };
        // The assertion holds on the changed line alone (#22921).
        assert_eq!(
            class(&source(old), &source(new), arguments, expected)?,
            "exposed",
            "{new} at {arguments}"
        );
        // A test file that changes the matchers is not run; the comparison by
        // itself earns nothing for the second edit.
        let assertion = format!("expect.extend({{}}); expect(ok({arguments})).toBe({expected});");
        assert_eq!(
            class_of_test(&source(old), &source(new), &assertion)?,
            "weakly_exposed",
            "{new} at {arguments}, comparison only"
        );
    }
    Ok(())
}

/// `.resolves` rejects a plain value, whatever it is.
#[test]
fn a_promise_check_of_a_plain_value_earns_nothing() -> Result<(), String> {
    let source = |operator: &str| {
        format!(
            "export function ok(n: number): number {{\n  if (n * 2 {operator} 50) {{\n    return 1;\n  }}\n  return 2;\n}}\n"
        )
    };
    for (body, class) in [
        ("await expect(ok(25)).resolves.toBe(1);", "weakly_exposed"),
        (
            "const read = ok(25); await expect(read).resolves.toBe(1);",
            "weakly_exposed",
        ),
        (
            "await expect(Promise.resolve(ok(25))).resolves.toBe(1);",
            "exposed",
        ),
        ("expect(ok(25)).toBe(1);", "exposed"),
    ] {
        assert_eq!(
            class_of_test(&source(">"), &source(">="), body)?,
            class,
            "{body}"
        );
    }
    Ok(())
}

/// Marks of code inside a compared text are text, and a comment may go on below.
#[test]
fn a_line_with_marks_in_its_texts_is_still_one_comparison() -> Result<(), String> {
    for (old, new, arguments, class_there) in [
        ("s === ';'", "s === ','", "','", "exposed"),
        ("s === 'a?b'", "s === 'a{b'", "'a{b'", "exposed"),
        ("s === '}'", "s === ']'", "'x'", "weakly_exposed"),
        ("s.length * 2 > 4", "s.length * 2 >= 4", "'ab'", "exposed"),
    ] {
        let source = |condition: &str| {
            format!(
                "export function ok(s: string): number {{\n  if ({condition}) {{ return 1; }} /* the limit,\n  see above */\n  return 2;\n}}\n"
            )
        };
        let expected = if class_there == "exposed" { "1" } else { "2" };
        assert_eq!(
            class(&source(old), &source(new), arguments, expected)?,
            class_there,
            "{new} at {arguments}"
        );
    }
    Ok(())
}
