//! RIPR-SPEC-0027 / #21726: a method written on one line is read like the same
//! method over several lines. Every case runs `ripr check`, the production
//! path.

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

/// The one finding for `<=` becoming `<` in `module`, tested by `test`.
fn finding_of(module: &str, test: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-one-line-method-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let at = module
        .lines()
        .position(|line| line.contains("<="))
        .ok_or("the module has no `<=`")?;
    let old = module.lines().nth(at).ok_or("no edited line")?;
    let new = old.replace("<=", "<");
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/m.ts", &module.replacen(old, &new, 1))?;
    write_file(
        root,
        "src/m.test.ts",
        &format!("import {{ expect, it, vi }} from \"vitest\";\n{test}\n"),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -{at} +{at} @@\n-{old}\n+{new}\n",
            at = at + 1,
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
        Some([finding]) if finding["probe"]["line"] == at + 1 => Ok(finding.clone()),
        _ => Err(format!("expected one finding on line {}: {report}", at + 1)),
    }
}

fn class_of(module: &str, test: &str) -> Result<String, String> {
    let finding = finding_of(module, test)?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class: {finding}"))
}

/// `min` is the boundary: only a call with equal arguments tells
/// `value <= min` from `value < min`.
fn module(method: &str) -> String {
    format!("export class N {{\n{method}\n}}\n")
}

fn call(receiver: &str, arguments: &str, expected: &str) -> String {
    format!(
        "import {{ N }} from \"./m\";\nit(\"reads\", () => {{ expect({receiver}.ok({arguments})).toBe({expected}); }});"
    )
}

#[test]
fn a_one_line_method_reads_like_the_same_method_over_several_lines() -> Result<(), String> {
    for (receiver, method) in [
        (
            "new N()",
            "  ok(value: number, min: number) {\n    return value <= min;\n  }",
        ),
        (
            "new N()",
            "  ok(value: number, min: number) { return value <= min; }",
        ),
        (
            "new N()",
            "  ok(value: number, min: number): boolean { return value <= min }",
        ),
        (
            "new N()",
            "  public ok(value: number, min: number): boolean { return value <= min; }",
        ),
        (
            "N",
            "  static ok(value: number, min: number): boolean { return value <= min; }",
        ),
    ] {
        let source = module(method);
        let at_boundary = class_of(&source, &call(receiver, "5, 5", "true"))?;
        assert_eq!(at_boundary, "exposed", "{method}");
        let far = class_of(&source, &call(receiver, "2, 5", "true"))?;
        assert_eq!(far, "weakly_exposed", "{method}");
    }
    Ok(())
}

#[test]
fn a_one_line_method_guard_needs_the_boundary_too() -> Result<(), String> {
    let source =
        module("  ok(value: number, min: number) { if (value <= min) { return 1 } return 0 }");
    assert_eq!(class_of(&source, &call("new N()", "5, 5", "1"))?, "exposed");
    assert_eq!(
        class_of(&source, &call("new N()", "2, 5", "1"))?,
        "weakly_exposed"
    );
    Ok(())
}

#[test]
fn a_one_line_comparison_with_a_computed_operand_is_not_a_returned_value() -> Result<(), String> {
    // Both versions return `true` for these arguments.
    for comparison in [
        "value + 1 <= min",
        "Math.abs(value) <= min",
        "value <= min - 1",
    ] {
        let method = module(&format!(
            "  ok(value: number, min: number) {{ return {comparison}; }}"
        ));
        let class = class_of(&method, &call("new N()", "1, 9", "true"))?;
        assert_eq!(class, "weakly_exposed", "method {comparison}");
        let function =
            format!("export function ok(value: number, min: number) {{ return {comparison}; }}\n");
        let test =
            "import { ok } from \"./m\";\nit(\"reads\", () => { expect(ok(1, 9)).toBe(true); });";
        assert_eq!(
            class_of(&function, test)?,
            "weakly_exposed",
            "function {comparison}"
        );
    }
    Ok(())
}
