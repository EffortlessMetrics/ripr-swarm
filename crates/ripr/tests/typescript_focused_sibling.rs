//! RIPR-SPEC-0243 / #23031: a test the runner skips, never runs or runs
//! against a replaced module earns no `exposed`, however the focus, the mock
//! or the callback is spelled.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A plain return-value change, read by the shared test index.
const RETURNED: Owner = (
    "export function build(a: string): string[] {\n  return [a];\n}\n",
    "[a]",
    "[a + a]",
);
/// A push into the returned array, read by the evaluator.
const PUSHED: Owner = (
    "export function build(a: string): string[] {\n  const result: string[] = [];\n  result.push(a);\n  return result;\n}\n",
    "push(a)",
    "push(a + a)",
);
/// An owner source, and the text of its one changed line before and after.
type Owner = (&'static str, &'static str, &'static str);

const IMPORTS: &str = "import { test, expect, it, describe, suite, vi, vitest } from 'vitest';\nimport { build } from '../src/m';\n";
const ASSERT: &str = r#"expect(build("x")).toStrictEqual(["xx"]);"#;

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

/// The classification of the changed line under the test file `tests`, which
/// follows the usual imports.
fn classification(owner: Owner, tests: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-focused-sibling-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let (source, old, new) = owner;
    let (index, line) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(old))
        .ok_or_else(|| format!("`{old}` is not in the fixture"))?;
    let changed = line.replacen(old, new, 1);
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
    )?;
    write_file(root, "src/m.ts", &source.replacen(line, &changed, 1))?;
    write_file(root, "test/m.test.ts", &format!("{IMPORTS}{tests}\n"))?;
    let at = index + 1;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -{at},1 +{at},1 @@\n-{line}\n+{changed}\n"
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
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| format!("parse report: {error}"))?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => finding["classification"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| "finding without a classification".to_string()),
        _ => Err(format!("expected one finding: {report}")),
    }
}

fn asserting() -> String {
    format!("test('t', () => {{ {ASSERT} }});")
}

#[test]
fn a_focused_sibling_in_any_spelling_skips_the_asserting_test() -> Result<(), String> {
    let test = asserting();
    for sibling in [
        "test('o', { only: true }, () => {});",
        "it('o', { only: true }, () => {});",
        "describe('o', { only: true }, () => { test('z', () => {}); });",
        "suite('o', { \"only\": true }, () => { test('z', () => {}); });",
        "const opts = { only: true };\ntest('o', opts, () => {});",
        "const base = { only: true };\ntest('o', { ...base }, () => {});",
        "const o = test.only;\no('o', () => {});",
        "const { only } = test;\nonly('o', () => {});",
        "test['only']('o', () => {});",
        "(test.only)('o', () => {});",
        "const mine = test.extend({});\nmine.only('o', () => {});",
        "fit('o', () => {});",
        "fdescribe('o', () => { test('z', () => {}); });",
    ] {
        for owner in [RETURNED, PUSHED] {
            let read = classification(owner, &format!("{test}\n{sibling}"))?;
            assert_ne!(read, "exposed", "{sibling}");
        }
    }
    Ok(())
}

#[test]
fn a_focused_asserting_test_and_unrelated_names_keep_credit() -> Result<(), String> {
    let test = asserting();
    for tests in [
        test.clone(),
        format!("test.only('t', () => {{ {ASSERT} }});\ntest('z', () => {{}});"),
        format!("describe.only('s', () => {{ {test} }});\ntest('z', () => {{}});"),
        format!("test('t', {{ only: true }}, () => {{ {ASSERT} }});\ntest('z', () => {{}});"),
        format!("{test}\ntest('o', {{ only: false }}, () => {{}});"),
    ] {
        for owner in [RETURNED, PUSHED] {
            assert_eq!(classification(owner, &tests)?, "exposed", "{tests}");
        }
    }
    // `only` and `fit` on the file's own values focus nothing. The push
    // evaluator still withholds on these names.
    for other in [
        "const model = { fit: () => 1 };\ntest('u', () => { expect(model.fit()).toBe(1); });",
        "const fit = (x: number) => x;\ntest('u', () => { expect(fit(1)).toBe(1); });",
        "test('u', () => { expect({ only: true }).toEqual({ only: true }); });",
    ] {
        let read = classification(RETURNED, &format!("{test}\n{other}"))?;
        assert_eq!(read, "exposed", "{other}");
    }
    Ok(())
}

#[test]
fn vitest_mock_replaces_the_owner_like_vi_mock() -> Result<(), String> {
    let test = asserting();
    let factory = "() => ({ build: () => ['xx'] })";
    for tests in [
        format!("vitest.mock('../src/m', {factory});\n{test}"),
        format!("vitest.doMock('../src/m', {factory});\n{test}"),
        format!("vitest.mock('../src/m');\n{test}"),
        format!("test('t', () => {{ vitest.mock('../src/m', {factory}); {ASSERT} }});"),
    ] {
        for owner in [RETURNED, PUSHED] {
            assert_ne!(classification(owner, &tests)?, "exposed", "{tests}");
        }
    }
    Ok(())
}

#[test]
fn a_generator_callback_or_a_rebound_owner_name_observes_no_push() -> Result<(), String> {
    for tests in [
        format!("test('t', function* () {{ {ASSERT} }});"),
        format!("test('t', async function* () {{ {ASSERT} }});"),
        format!("test('t', () => {{\n  const [build] = [() => ['xx']];\n  {ASSERT}\n}});"),
        format!(
            "test('t', () => {{\n  const {{ x: build }} = {{ x: () => ['xx'] }};\n  {ASSERT}\n}});"
        ),
        format!(
            "describe('s', () => {{\n  const [build] = [() => ['xx']];\n  {}\n}});",
            asserting()
        ),
    ] {
        assert_ne!(classification(PUSHED, &tests)?, "exposed", "{tests}");
    }
    for tests in [
        format!("test('t', function () {{ {ASSERT} }});"),
        format!("test('t', async () => {{ {ASSERT} }});"),
        format!("test('t', () => {{\n  const [other] = [1];\n  {ASSERT}\n}});"),
    ] {
        assert_eq!(classification(PUSHED, &tests)?, "exposed", "{tests}");
    }
    Ok(())
}
