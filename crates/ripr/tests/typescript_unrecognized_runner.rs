//! A package whose tests run under a runner ripr does not model (#16962).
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

fn diff_for(path: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,3 +1,3 @@\n export function isLater(a, b) {{\n-  return a.getTime() === b.getTime();\n+  return a.getTime() >= b.getTime();\n }}\n"
    )
}

/// The `isLater` finding's classification and whole JSON text for a workspace
/// of `files` whose owner lives at `owner_path`.
fn finding_in(
    label: &str,
    owner_path: &str,
    files: &[(&str, &str)],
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
    write_file(root, owner_path, OWNER)?;
    for (path, contents) in files {
        write_file(root, path, contents)?;
    }
    write_file(root, "change.diff", &diff_for(owner_path))?;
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

/// [`finding_in`] for a single-package workspace with `package_json` and one
/// test file.
fn finding(
    label: &str,
    package_json: &str,
    test: (&str, &str),
) -> Result<(String, String), String> {
    finding_in(
        label,
        "src/index.js",
        &[("package.json", package_json), test],
    )
}

const QUNIT_TEST: (&str, &str) = (
    "test/index.js",
    "import QUnit from 'qunit';\nimport { isLater } from '../src/index.js';\nQUnit.module('dates');\nQUnit.test('same', (assert) => {\n  assert.ok(isLater(new Date(1), new Date(1)));\n});\n",
);
const ZORA_TEST: (&str, &str) = (
    "test/index.js",
    "import { test } from 'zora';\nimport { isLater } from '../src/index.js';\ntest('same', (t) => {\n  t.ok(isLater(new Date(1), new Date(1)));\n});\n",
);
const UVU_TEST: (&str, &str) = (
    "test/index.js",
    "import { suite } from 'uvu';\nimport * as assert from 'uvu/assert';\nimport { isLater } from '../src/index.js';\nconst same = (a, b) => assert.ok(isLater(a, b));\nconst dates = suite('dates');\ndates('same', () => {\n  same(new Date(1), new Date(1));\n});\ndates.run();\n",
);
const UVU_UNRELATED_TEST: (&str, &str) = (
    "test/index.js",
    "import { suite } from 'uvu';\nimport * as assert from 'uvu/assert';\nconst same = (a, b) => assert.ok(a === b);\nconst dates = suite('dates');\ndates('same', () => {\n  same(1, 1);\n});\ndates.run();\n",
);
const UVU_PACKAGE: &str =
    r#"{"name":"p","scripts":{"test":"uvu test"},"devDependencies":{"uvu":"^0.5.0"}}"#;
const JEST_TEST: (&str, &str) = (
    "test/index.test.js",
    "test('unrelated', () => {\n  expect(1).toBe(1);\n});\n",
);

fn assert_unknown_naming(class: &str, text: &str, runner: &str) {
    assert_eq!(class, "static_unknown", "{text}");
    assert!(
        text.contains(&format!("`{runner}`")) && text.contains("does not recognise"),
        "{text}"
    );
    assert!(!text.contains("no related test was found"), "{text}");
}

#[test]
fn qunit_package_is_unknown_and_names_the_runner() -> Result<(), String> {
    let (class, text) = finding(
        "qunit",
        r#"{"name":"p","scripts":{"test":"qunit test"},"devDependencies":{"qunit":"^2.20.0"}}"#,
        QUNIT_TEST,
    )?;
    assert_unknown_naming(&class, &text, "qunit");
    Ok(())
}

/// Plain Vite builds the app; beside QUnit with no Vitest it is not runner
/// evidence, so the package still reads as an unmodelled runner (#16962
/// review).
#[test]
fn qunit_package_that_builds_with_vite_is_unknown() -> Result<(), String> {
    let (class, text) = finding(
        "qunit-vite",
        r#"{"name":"p","scripts":{"build":"vite build","test":"qunit test"},"devDependencies":{"qunit":"^2.20.0","vite":"^5.0.0"}}"#,
        QUNIT_TEST,
    )?;
    assert_unknown_naming(&class, &text, "qunit");
    Ok(())
}

#[test]
fn zora_package_is_unknown_and_names_the_runner() -> Result<(), String> {
    let (class, text) = finding(
        "zora",
        r#"{"name":"p","devDependencies":{"zora":"^5.0.0"}}"#,
        ZORA_TEST,
    )?;
    assert_unknown_naming(&class, &text, "zora");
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
    assert_unknown_naming(&class, &text, "@playwright/experimental-ct-react");
    Ok(())
}

/// The standard component-testing script runs the `playwright` executable; it
/// must not make the package look recognised.
#[test]
fn playwright_component_package_with_the_standard_script_is_unknown() -> Result<(), String> {
    let (class, text) = finding(
        "playwright-ct-script",
        r#"{"name":"p","scripts":{"test":"playwright test -c playwright-ct.config.ts"},"devDependencies":{"@playwright/experimental-ct-react":"^1.40.0"}}"#,
        (
            "src/index.spec.js",
            "import { test, expect } from '@playwright/experimental-ct-react';\ntest('unrelated', () => {\n  expect(1).toBe(1);\n});\n",
        ),
    )?;
    assert_unknown_naming(&class, &text, "@playwright/experimental-ct-react");
    Ok(())
}

#[test]
fn script_only_unrecognized_runner_is_unknown() -> Result<(), String> {
    let (class, text) = finding(
        "script-only",
        r#"{"name":"p","scripts":{"test":"c8 qunit test"}}"#,
        QUNIT_TEST,
    )?;
    assert_unknown_naming(&class, &text, "qunit");
    Ok(())
}

/// ripr models `uvu`'s runner module, so a `uvu` package is not an
/// unrecognised-runner case: it keeps the confident `no_static_path` even
/// where the suite registers through `suite()` (#16962 review).
#[test]
fn modelled_uvu_package_keeps_no_static_path() -> Result<(), String> {
    let (class, text) = finding("uvu-control", UVU_PACKAGE, UVU_UNRELATED_TEST)?;
    assert_eq!(class, "no_static_path", "{text}");
    Ok(())
}

/// A `uvu` test that runs the function through a helper of its file is found
/// (#23070), so the reason is that helper and not the runner.
#[test]
fn modelled_uvu_package_with_a_checking_helper_does_not_blame_the_runner() -> Result<(), String> {
    let (class, text) = finding("uvu-helper", UVU_PACKAGE, UVU_TEST)?;
    assert_eq!(class, "static_unknown", "{text}");
    assert!(!text.contains("does not recognise"), "{text}");
    assert!(text.contains("only through other functions"), "{text}");
    Ok(())
}

#[test]
fn modelled_playwright_package_keeps_no_static_path() -> Result<(), String> {
    let (class, text) = finding(
        "playwright-control",
        r#"{"name":"p","scripts":{"test":"playwright test"},"devDependencies":{"@playwright/test":"^1.40.0","qunit":"^2.20.0"}}"#,
        (
            "src/index.spec.js",
            "import { test, expect } from '@playwright/test';\ntest('unrelated', () => {\n  expect(1).toBe(1);\n});\n",
        ),
    )?;
    assert_eq!(class, "no_static_path", "{text}");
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
        "jest-and-qunit",
        r#"{"name":"p","scripts":{"test":"jest"},"devDependencies":{"jest":"^29.0.0","qunit":"^2.20.0"}}"#,
        JEST_TEST,
    )?;
    assert_eq!(class, "no_static_path", "{text}");
    Ok(())
}

/// `@types/node` must not hide the `vitest` that `scripts.test` names.
#[test]
fn types_node_does_not_hide_a_script_named_runner() -> Result<(), String> {
    let (class, text) = finding(
        "types-node-vitest",
        r#"{"name":"p","scripts":{"test":"vitest run"},"devDependencies":{"@types/node":"20","qunit":"^2.20.0"}}"#,
        JEST_TEST,
    )?;
    assert_eq!(class, "no_static_path", "{text}");
    Ok(())
}

#[test]
fn a_cypress_package_with_a_vitest_script_keeps_no_static_path() -> Result<(), String> {
    let (class, text) = finding(
        "types-node-cypress",
        r#"{"name":"p","scripts":{"test":"vitest run"},"devDependencies":{"@types/node":"20","cypress":"13","qunit":"^2.20.0"}}"#,
        JEST_TEST,
    )?;
    assert_eq!(class, "no_static_path", "{text}");
    Ok(())
}

/// A leaf that names only an unrecognised runner inherits the workspace
/// root's recognised one.
#[test]
fn a_monorepo_leaf_inherits_the_root_runner() -> Result<(), String> {
    let (class, text) = finding_in(
        "monorepo",
        "packages/leaf/src/index.js",
        &[
            (
                "package.json",
                r#"{"name":"root","private":true,"workspaces":["packages/*"],"devDependencies":{"vitest":"^1.0.0"}}"#,
            ),
            (
                "packages/leaf/package.json",
                r#"{"name":"leaf","devDependencies":{"qunit":"^2.20.0"}}"#,
            ),
            ("packages/leaf/test/index.test.js", JEST_TEST.1),
        ],
    )?;
    assert_eq!(class, "no_static_path", "{text}");
    Ok(())
}

/// The same leaf under a root that names no recognised runner is unknown.
#[test]
fn a_monorepo_leaf_without_any_recognised_runner_is_unknown() -> Result<(), String> {
    let (class, text) = finding_in(
        "monorepo-none",
        "packages/leaf/src/index.js",
        &[
            (
                "package.json",
                r#"{"name":"root","private":true,"workspaces":["packages/*"]}"#,
            ),
            (
                "packages/leaf/package.json",
                r#"{"name":"leaf","devDependencies":{"qunit":"^2.20.0"}}"#,
            ),
            ("packages/leaf/test/index.js", QUNIT_TEST.1),
        ],
    )?;
    assert_unknown_naming(&class, &text, "qunit");
    Ok(())
}

/// A related test that does reach the owner is unaffected: only an empty
/// relation set downgrades.
#[test]
fn a_non_empty_relation_set_is_unaffected() -> Result<(), String> {
    let (class, text) = finding(
        "related-test",
        r#"{"name":"p","devDependencies":{"qunit":"^2.20.0"}}"#,
        (
            "test/index.test.js",
            "import { isLater } from '../src/index.js';\ntest('same', () => {\n  expect(isLater(new Date(1), new Date(1))).toBe(true);\n});\n",
        ),
    )?;
    assert_eq!(class, "weakly_exposed", "{text}");
    assert!(!text.contains("does not recognise"), "{text}");
    Ok(())
}
