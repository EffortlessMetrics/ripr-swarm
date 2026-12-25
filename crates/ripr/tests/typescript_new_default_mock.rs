//! A literal default the change adds to a call, recorded by a mock (#21212).
//!
//! `devtools.setPosition(position || 'bottom')` replaced a call behind an `if`.
//! `expect(setPositionMock).toHaveBeenCalledWith('bottom')` passes only when
//! that line ran without a position, so it catches a mistake there. The mock is
//! not handed to the function: the test file replaces the class, or spies on its
//! prototype. Every case runs `ripr check`, the production path.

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

const DEVTOOLS: &str = "export const FALLBACK = 'bottom';
export class Devtools {
  setPosition(_at: string) {}
  setSize(_at: string) {}
}
";
const GUARDED: &str = "if (position) { devtools.setPosition(position); }";
const DEFAULTED: &str = "devtools.setPosition(position || 'bottom');";
/// The test file replaces the class; its method is the mock.
const REPLACED: &str = "const setPositionMock = vi.fn();\n\
vi.mock('../src/devtools', () => ({ Devtools: vi.fn(function (this: any) { this.setPosition = setPositionMock; }) }));";

/// Whether some finding on the changed line reads `exposed`, after `old`
/// became `DEFAULTED` in front of `then`, beside a test file that runs `setup`
/// at its top and `body` in its test.
fn is_credited(old: &str, then: &str, setup: &str, body: &str) -> Result<bool, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-new-default-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/devtools.ts", DEVTOOLS)?;
    write_file(
        root,
        "src/open.ts",
        &format!(
            "import {{ Devtools, FALLBACK }} from './devtools';\n\nexport function open(position?: string) {{\n  const devtools = new Devtools();\n  {DEFAULTED}\n  {then}\n}}\n"
        ),
    )?;
    write_file(
        root,
        "test/open.test.ts",
        &format!(
            "import {{ expect, test, vi }} from 'vitest';\nimport {{ Devtools }} from '../src/devtools';\nimport {{ open }} from '../src/open';\n\n{setup}\n\ntest('places it', () => {{\n  {body}\n}});\n"
        ),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/open.ts b/src/open.ts\n--- a/src/open.ts\n+++ b/src/open.ts\n@@ -5,1 +5,1 @@\n-  {old}\n+  {DEFAULTED}\n"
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
            "ripr check failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("parse ripr check JSON: {error}"))?;
    let findings = report["findings"].as_array().ok_or("no findings")?;
    if findings.is_empty() {
        return Err(format!("no finding for `{body}`"));
    }
    Ok(findings
        .iter()
        .any(|finding| finding["classification"] == "exposed"))
}

#[test]
fn a_recorded_new_default_is_credited_only_when_the_line_is_its_one_source() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (label, credited, old, then, setup, body) in [
        (
            "file mock",
            true,
            GUARDED,
            "",
            REPLACED,
            "open();\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "spy",
            true,
            GUARDED,
            "",
            "",
            "const placed = vi.spyOn(Devtools.prototype, 'setPosition');\n  open();\n  expect(placed).toHaveBeenCalledWith('bottom');",
        ),
        (
            "test names it",
            false,
            GUARDED,
            "",
            REPLACED,
            "open('bottom');\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "other value",
            false,
            GUARDED,
            "",
            REPLACED,
            "open('top');\n  expect(setPositionMock).toHaveBeenCalledWith('top');",
        ),
        (
            "other method",
            false,
            GUARDED,
            "",
            "const setPositionMock = vi.fn();\nvi.mock('../src/devtools', () => ({ Devtools: vi.fn(function (this: any) { this.setSize = setPositionMock; }) }));",
            "open();\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "two methods",
            false,
            GUARDED,
            "",
            "const setPositionMock = vi.fn();\nvi.mock('../src/devtools', () => ({ Devtools: vi.fn(function (this: any) { this.setPosition = setPositionMock; this.setSize = setPositionMock; }) }));",
            "open();\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "second source",
            false,
            GUARDED,
            "devtools.setSize('bottom');",
            REPLACED,
            "open();\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "second call",
            false,
            GUARDED,
            "devtools.setPosition(FALLBACK);",
            REPLACED,
            "open();\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "old default",
            false,
            "devtools.setPosition(position || FALLBACK);",
            "",
            REPLACED,
            "open();\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "old literal",
            false,
            "devtools.setPosition(position ?? 'bottom');",
            "",
            REPLACED,
            "open();\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
        (
            "negated",
            false,
            GUARDED,
            "",
            REPLACED,
            "open('top');\n  expect(setPositionMock).not.toHaveBeenCalledWith('bottom');",
        ),
        (
            "mock called by test",
            false,
            GUARDED,
            "",
            REPLACED,
            "open('top');\n  setPositionMock(PLACE);\n  expect(setPositionMock).toHaveBeenCalledWith('bottom');",
        ),
    ] {
        if is_credited(old, then, setup, body)? != credited {
            wrong.push(format!("{label}: expected credit {credited}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}
