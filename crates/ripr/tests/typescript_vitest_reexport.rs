//! RIPR-SPEC-0243 / #21309: a test file that takes its runner API from a package
//! that re-exports Vitest is a Vitest test file. Every row is driven through the
//! built binary.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The one finding for `n * 2` changed to `n * 3` in `src/double.ts`.
fn finding(package: &str, test: &str) -> Result<Value, String> {
    finding_on("n * 2", "n * 3", "", package, test)
}

/// The one finding for `return old` changed to `return new` in
/// `src/double.ts`, below the lines `before`.
fn finding_on(
    old: &str,
    new: &str,
    before: &str,
    package: &str,
    test: &str,
) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-vitest-reexport-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "package.json", package)?;
    write_file(
        root,
        "src/double.ts",
        &format!("export function double(n: number) {{\n{before}  return {new}\n}}\n"),
    )?;
    write_file(root, "src/double.test.ts", test)?;
    let line = 2 + before.lines().count();
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/double.ts b/src/double.ts\n--- a/src/double.ts\n+++ b/src/double.ts\n@@ -{line} +{line} @@\n-  return {old}\n+  return {new}\n"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => Ok(finding.clone()),
        _ => Err(format!("expected one finding: {report}")),
    }
}

const VITEST: &str = r#"{"type":"module","devDependencies":{"vitest":"*","vite-plus":"*"}}"#;
const VITE_PLUS: &str = r#"{"type":"module","devDependencies":{"vite-plus":"*"}}"#;

fn doubles(module: &str, matcher: &str) -> String {
    format!(
        "import {{ expect, it }} from '{module}'\nimport {{ double }} from './double'\n\nit('doubles', () => {{\n  expect(double(3)).{matcher}\n}})\n"
    )
}

#[test]
fn a_test_that_imports_vitest_through_a_reexport_is_read() -> Result<(), String> {
    for module in ["vitest", "vite-plus/test", "@effect/vitest"] {
        for (matcher, class) in [("toBe(9)", "exposed"), ("toBeDefined()", "weakly_exposed")] {
            let finding = finding(VITEST, &doubles(module, matcher))?;
            if finding["classification"] != class {
                return Err(format!("{module} {matcher}: {finding}"));
            }
        }
    }
    Ok(())
}

#[test]
fn an_import_that_is_not_the_reexport_gains_nothing() -> Result<(), String> {
    for module in ["vite-plus/test/browser", "some-runner"] {
        let finding = finding(VITEST, &doubles(module, "toBe(9)"))?;
        if finding["classification"] == "exposed" {
            return Err(format!("{module}: {finding}"));
        }
    }
    // The wrapper's own methods are not Vitest registrations.
    let test = doubles("@effect/vitest", "toBe(9)").replace("it('doubles'", "it.effect('doubles'");
    let finding = finding(VITEST, &test)?;
    if finding["classification"] == "exposed" {
        return Err(format!("it.effect: {finding}"));
    }
    Ok(())
}

#[test]
fn a_vite_plus_project_gets_its_own_test_command() -> Result<(), String> {
    for (package, framework, command) in [
        (
            VITE_PLUS,
            "vite-plus",
            "npx --no-install vp test run src/double.test.ts",
        ),
        (
            VITEST,
            "vitest",
            "npx --no-install vitest run src/double.test.ts",
        ),
    ] {
        let finding = finding(package, &doubles("vite-plus/test", "toBeDefined()"))?;
        let evidence = finding["evidence"].to_string();
        for line in [
            format!("typescript_framework_hint: {framework}\""),
            format!("typescript_verify_command: {command}\""),
        ] {
            if !evidence.contains(line.trim_end_matches('"')) {
                return Err(format!("missing `{line}`: {evidence}"));
            }
        }
    }
    Ok(())
}

/// A program that writes test files returns the import line as text. The test
/// expects the other branch, so it passes on the old and the new code.
#[test]
fn an_import_line_inside_a_string_stays_the_text_it_is() -> Result<(), String> {
    let line = |module: &str| format!("\"import {{ it }} from '{module}'\"");
    let before = format!("  if (n < 5) return {}\n", line("vitest"));
    let test = "import { expect, it } from 'vitest'\nimport { double } from './double'\n\nit('writes', () => {\n  expect(double(1)).toBe(\"import { it } from 'vitest'\")\n})\n";
    for module in ["vite-plus/test", "@effect/vitest", "chai"] {
        let finding = finding_on(&line("mocha"), &line(module), &before, VITEST, test)?;
        if finding["classification"] == "exposed" {
            return Err(format!("{module}: {finding}"));
        }
    }
    Ok(())
}
