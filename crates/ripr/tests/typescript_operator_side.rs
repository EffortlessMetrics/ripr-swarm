//! RIPR-SPEC-0027 / #22276: an edit of only the comparison operator is tested
//! beside the compared value when both versions agree at the value itself.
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

type Answer = fn(i64) -> bool;

const OPERATORS: [(&str, Answer); 6] = [
    ("===", |x| x == 10),
    ("!==", |x| x != 10),
    ("<", |x| x < 10),
    ("<=", |x| x <= 10),
    (">", |x| x > 10),
    (">=", |x| x >= 10),
];

/// The one finding for `x <old> 10` becoming `x <new> 10`, where `before` runs
/// ahead of the comparison and the only test calls `f(<input>)`.
fn finding(before: &str, [old, new]: [&str; 2], input: i64, answer: i64) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-operator-side-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        "{\"scripts\":{\"test\":\"vitest run\"},\"devDependencies\":{\"vitest\":\"*\"}}\n",
    )?;
    write_file(
        root,
        "src/f.ts",
        &format!(
            "export function f(x: number): number {{\n  {before}\n  if (x {new} 10) {{\n    return 1;\n  }}\n  return 2;\n}}\n"
        ),
    )?;
    write_file(
        root,
        "tests/f.test.ts",
        &format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ f }} from '../src/f';\n\nit('answers', () => {{\n  expect(f({input})).toBe({answer});\n}});\n"
        ),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/f.ts b/src/f.ts\n--- a/src/f.ts\n+++ b/src/f.ts\n@@ -3 +3 @@\n-  if (x {old} 10) {{\n+  if (x {new} 10) {{\n"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("check output is not JSON ({error})"))?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => Ok(finding.clone()),
        _ => Err(format!("expected one finding: {report}")),
    }
}

#[test]
fn a_test_is_credited_only_where_the_two_operators_differ() -> Result<(), String> {
    for (old, was) in OPERATORS {
        for (new, is) in OPERATORS {
            // Where they differ at 10, 10 is the input to name, as before.
            if old == new || was(10) != is(10) {
                continue;
            }
            for input in [5, 9, 10, 11, 15] {
                let answer = if is(input) { 1 } else { 2 };
                let finding = finding("", [old, new], input, answer)?;
                let case = format!("{old} to {new} at {input}: {finding}");
                if was(input) != is(input) {
                    assert_eq!(finding["classification"], "exposed", "{case}");
                    continue;
                }
                assert_eq!(finding["classification"], "weakly_exposed", "{case}");
                let asked = if was(11) != is(11) { 11 } else { 9 };
                assert_eq!(
                    finding["typescript_repair_packet"]["assertion_shape"],
                    format!("expect(f({asked})).toBe(expected)"),
                    "{case}"
                );
            }
        }
    }
    Ok(())
}

/// The function's own code can take the input away before the comparison, or
/// give both answers the same result.
#[test]
fn an_input_that_changes_no_result_earns_nothing_and_is_not_offered() -> Result<(), String> {
    for before in [
        "x = x - 10;",
        "x -= 10;",
        "(x as any) = 0;",
        "x! -= 10;",
        "arguments[0] = 0;",
        "if (x > 10) return 2;",
        "if (x !== 10) return 2;",
        "const t = x > 10; if (t) return 2;",
        "switch (x) { case 11: return 2; }",
        "while (x > 10) x--;",
    ] {
        let finding = finding(before, ["===", ">="], 11, 2)?;
        assert_eq!(
            finding["classification"], "weakly_exposed",
            "{before}: {finding}"
        );
        assert_ne!(
            finding["preview_actionability"]["repair_packet_ready"], true,
            "{before}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn an_input_that_passes_an_earlier_guard_is_credited() -> Result<(), String> {
    // 11 is taken away; 9 still tells `<` from `>`.
    let before = "if (x > 10) return 2;";
    let finding = finding(before, ["<", ">"], 9, 2)?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    Ok(())
}
