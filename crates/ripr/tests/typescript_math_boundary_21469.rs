//! A comparison boundary read by evaluating both versions (#21469), through
//! `ripr check` on a workspace on disk. Every withheld case has a credited
//! twin that differs only in the property under test.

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

/// The classes `ripr check` gives an edit of `price`'s return from `old` to
/// `new`, tested by `body`, with `files` beside it and `head` above it.
fn classes(
    head: &str,
    (old, new): (&str, &str),
    body: &str,
    files: &[(&str, &str)],
) -> Result<Vec<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-math-boundary-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "src/price.ts",
        &format!("{head}export function price(x: number, y: number) {{\n  return {new};\n}}\n"),
    )?;
    let helper = if files.iter().any(|(path, _)| *path == "tests/util.ts") {
        "import { prepare } from './util';\n"
    } else {
        ""
    };
    write_file(
        root,
        "tests/price.test.ts",
        &format!(
            "import {{ expect, test }} from 'vitest';\nimport {{ price }} from '../src/price';\n{helper}\ntest('t', () => {{\n{body}\n}});\n"
        ),
    )?;
    for (path, contents) in files {
        write_file(root, path, contents)?;
    }
    let line = head.lines().count() + 2;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/price.ts b/src/price.ts\n--- a/src/price.ts\n+++ b/src/price.ts\n@@ -{line},1 +{line},1 @@\n-  return {old};\n+  return {new};\n"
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
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report["findings"].as_array().ok_or("no findings array")?;
    Ok(findings
        .iter()
        .filter_map(|finding| finding["classification"].as_str().map(str::to_string))
        .collect())
}

fn is_exposed(classes: &[String]) -> bool {
    classes.iter().any(|class| class == "exposed")
}

const FLOOR: (&str, &str) = (
    "Math.floor(x / 2) > 100 ? 'bulk' : 'unit'",
    "Math.floor(x / 2) >= 100 ? 'bulk' : 'unit'",
);
const FLOOR_BODY: &str = "  expect(price(201, 1)).toBe('bulk');";

#[test]
fn a_skipped_assertion_on_a_literal_boundary_earns_nothing() -> Result<(), String> {
    for (old, new, input, result) in [
        (
            "x >= 100 && x <= 500 ? 'bulk' : 'unit'",
            "x > 100 && x <= 500 ? 'bulk' : 'unit'",
            "100",
            "bulk",
        ),
        (
            "x >= 100 || x === 7 ? 'bulk' : 'unit'",
            "x > 100 || x === 7 ? 'bulk' : 'unit'",
            "100",
            "bulk",
        ),
        (
            "x >= 100 && y === 1 ? 'bulk' : 'unit'",
            "x > 100 && y === 1 ? 'bulk' : 'unit'",
            "100",
            "bulk",
        ),
        (
            "x >= 500 ? 'mega' : x >= 100 ? 'bulk' : 'unit'",
            "x >= 500 ? 'mega' : x > 100 ? 'bulk' : 'unit'",
            "100",
            "bulk",
        ),
    ] {
        let assertion = format!("  expect(price({input}, 1)).toBe('{result}');");
        let runs = classes("", (old, new), &assertion, &[])?;
        assert!(is_exposed(&runs), "{new}: {runs:?}");
        let skipped = format!("  if (Math.random() < 2) return;\n{assertion}");
        let skipped = classes("", (old, new), &skipped, &[])?;
        assert!(!skipped.is_empty(), "{new}: no finding");
        assert!(!is_exposed(&skipped), "{new}: {skipped:?}");
    }
    Ok(())
}

#[test]
fn a_math_function_another_file_may_replace_earns_nothing() -> Result<(), String> {
    const PATCH_CALL: &str = "import { patch } from './patch';\npatch();\n";
    const CONFIG: &str = "export default { test: { setupFiles: ['./tests/setup.ts'] } };\n";
    for (label, head, body, files) in [
        (
            "called by the owner's module",
            PATCH_CALL,
            FLOOR_BODY.to_string(),
            vec![(
                "src/patch.ts",
                "export const patch = () => { Math.floor = () => 0; };\n",
            )],
        ),
        (
            "assigned as a whole",
            PATCH_CALL,
            FLOOR_BODY.to_string(),
            vec![(
                "src/patch.ts",
                "export const patch = () => { Object.assign(Math, { floor: () => 0 }); };\n",
            )],
        ),
        (
            "in a test helper",
            "",
            format!("  prepare();\n{FLOOR_BODY}"),
            vec![(
                "tests/util.ts",
                "export const prepare = () => { (Math as any).floor = () => 0; };\n",
            )],
        ),
        (
            "in a setup file",
            "",
            FLOOR_BODY.to_string(),
            vec![
                ("vitest.config.ts", CONFIG),
                ("tests/setup.ts", "Math.floor = () => 0;\n"),
            ],
        ),
    ] {
        let found = classes(head, FLOOR, &body, &files)?;
        assert!(!found.is_empty(), "{label}: no finding");
        assert!(!is_exposed(&found), "{label}: {found:?}");
        // The same files reading `Math` replace nothing.
        let reading: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, contents)| {
                let reads = match *path {
                    "src/patch.ts" => "export const patch = () => Math.floor(1.5);\n",
                    "tests/util.ts" => {
                        "const { floor } = Math;\nexport const prepare = () => floor(1.5);\n"
                    }
                    "tests/setup.ts" => "export const half = Math.floor;\n",
                    _ => contents,
                };
                (*path, reads)
            })
            .collect();
        let found = classes(head, FLOOR, &body, &reading)?;
        assert!(is_exposed(&found), "{label}, reading only: {found:?}");
    }
    Ok(())
}
