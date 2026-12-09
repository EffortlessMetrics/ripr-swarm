//! A package whose tests run under a runner ripr does not recognise (#16962).
//!
//! An empty relation set there says nothing about whether the suite reaches the
//! owner, so the finding is `static_unknown` and names the runner, not the
//! confident `no_static_path`. A recognised runner keeps `no_static_path`.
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

const OWNER: &str = "export function isLater(a, b) {\n  return a.getTime() >= b.getTime();\n}\n";
const DIFF: &str = "diff --git a/src/index.js b/src/index.js\n--- a/src/index.js\n+++ b/src/index.js\n@@ -1,3 +1,3 @@\n export function isLater(a, b) {\n-  return a.getTime() === b.getTime();\n+  return a.getTime() >= b.getTime();\n }\n";

/// The `isLater` finding's classification and whole JSON text for a package
/// with `package_json` and one test file that never calls the owner.
fn finding(
    label: &str,
    package_json: &str,
    test: (&str, &str),
) -> Result<(String, String), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-unrecognized-runner-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "package.json", package_json)?;
    write_file(root, "src/index.js", OWNER)?;
    write_file(root, test.0, test.1)?;
    write_file(root, "change.diff", DIFF)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{label}: run ripr: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "{label}: check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{label}: no findings array"))?;
    let found = findings
        .iter()
        .find(|finding| {
            finding["probe"]["owner"]
                .as_str()
                .is_some_and(|owner| owner.ends_with("isLater"))
        })
        .ok_or_else(|| format!("{label}: expected an `isLater` finding in {findings:?}"))?;
    let class = found["classification"]
        .as_str()
        .ok_or_else(|| format!("{label}: finding has no classification"))?
        .to_string();
    Ok((class, found.to_string()))
}

const UVU_TEST: (&str, &str) = (
    "test/index.js",
    "import { suite } from 'uvu';\nimport * as assert from 'uvu/assert';\nimport { isLater } from '../src/index.js';\nconst same = (a, b) => assert.ok(isLater(a, b));\nconst dates = suite('dates');\ndates('same', () => {\n  same(new Date(1), new Date(1));\n});\ndates.run();\n",
);
const JEST_TEST: (&str, &str) = (
    "test/index.test.js",
    "test('unrelated', () => {\n  expect(1).toBe(1);\n});\n",
);

#[test]
fn uvu_package_is_unknown_and_names_the_runner() -> Result<(), String> {
    let (class, text) = finding(
        "uvu",
        r#"{"name":"p","scripts":{"test":"uvu test"},"devDependencies":{"uvu":"^0.5.0"}}"#,
        UVU_TEST,
    )?;
    assert_eq!(class, "static_unknown", "{text}");
    assert!(
        text.contains("`uvu`") && text.contains("does not recognise"),
        "{text}"
    );
    assert!(!text.contains("no related test was found"), "{text}");
    Ok(())
}

#[test]
fn playwright_component_package_is_unknown_and_names_the_runner() -> Result<(), String> {
    let (class, text) = finding(
        "playwright-ct",
        r#"{"name":"p","scripts":{"test-ct":"playwright test -c playwright-ct.config.ts"},"devDependencies":{"@playwright/experimental-ct-react":"^1.40.0"}}"#,
        (
            "src/index.spec.js",
            "import { test, expect } from '@playwright/experimental-ct-react';\ntest('unrelated', () => {\n  expect(1).toBe(1);\n});\n",
        ),
    )?;
    assert_eq!(class, "static_unknown", "{text}");
    assert!(text.contains("@playwright/experimental-ct-react"), "{text}");
    Ok(())
}

#[test]
fn script_only_unrecognized_runner_is_unknown() -> Result<(), String> {
    let (class, text) = finding(
        "script-only",
        r#"{"name":"p","scripts":{"test":"c8 uvu test"}}"#,
        UVU_TEST,
    )?;
    assert_eq!(class, "static_unknown", "{text}");
    Ok(())
}

#[test]
fn recognised_runner_keeps_no_static_path() -> Result<(), String> {
    let (class, text) = finding(
        "jest-control",
        r#"{"name":"p","scripts":{"test":"jest"},"devDependencies":{"jest":"^29.0.0"}}"#,
        JEST_TEST,
    )?;
    assert_eq!(class, "no_static_path", "{text}");
    Ok(())
}

#[test]
fn a_recognised_runner_beside_an_unrecognised_one_keeps_no_static_path() -> Result<(), String> {
    let (class, text) = finding(
        "jest-and-uvu",
        r#"{"name":"p","scripts":{"test":"jest"},"devDependencies":{"jest":"^29.0.0","uvu":"^0.5.0"}}"#,
        JEST_TEST,
    )?;
    assert_eq!(class, "no_static_path", "{text}");
    Ok(())
}
