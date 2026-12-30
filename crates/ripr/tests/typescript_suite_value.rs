//! RIPR-SPEC-0243 decision 19a / #20704: a call bound in a `describe` body or at
//! file level relates to the tests that read it, and a component rendered under
//! its default-import name is the component. Every row is driven through the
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

/// The JSON report for a one-line edit (`from` to `to`) of the owner file
/// `src/owner.tsx`, with `files` as the rest of the project.
fn report(files: &[(&str, &str)], source: &str, from: &str, to: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let at = source
        .lines()
        .position(|line| line.contains(from))
        .ok_or_else(|| format!("`{from}` is not in the owner"))?;
    let old_line = source.lines().nth(at).ok_or("missing old line")?;
    let new_line = old_line.replacen(from, to, 1);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-suite-value-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","devDependencies":{"vitest":"*","react":"*"}}"#,
    )?;
    for (path, contents) in files {
        write_file(root, path, contents)?;
    }
    write_file(
        root,
        "src/owner.tsx",
        &source.replacen(old_line, &new_line, 1),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/owner.tsx b/src/owner.tsx\n--- a/src/owner.tsx\n+++ b/src/owner.tsx\n@@ -{line} +{line} @@\n-{old_line}\n+{new_line}\n",
            line = at + 1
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
        Some([_]) => Ok(report),
        _ => Err(format!("expected one finding: {report}")),
    }
}

const ADD: &str = "export function add(a: number, b: number) {
  return a + b
}
";

const LOADER: &str = "const ReactContentLoaderCode = () => (
  <svg role=\"img\">
    <rect width=\"67\" height=\"11\" />
  </svg>
)

export default ReactContentLoaderCode
";

const HEAD: &str = "import { beforeEach, describe, expect, test, vi } from 'vitest'
import { add } from '../src/owner'
";

const RENDER_HEAD: &str = "import renderer from 'react-test-renderer'
import { describe, expect, test } from 'vitest'
import CodeStyle from '../src/owner'
";

fn class_of(report: &Value) -> &str {
    report["findings"][0]["classification"]
        .as_str()
        .unwrap_or_default()
}

/// The class of `a + b` changed to `a - b` under one test file.
fn sum_class(test: &str) -> Result<String, String> {
    let test = format!("{HEAD}{test}");
    let report = report(&[("test/owner.test.tsx", &test)], ADD, "a + b", "a - b")?;
    Ok(class_of(&report).to_string())
}

#[test]
fn a_call_bound_in_a_describe_body_reaches_the_test_that_reads_it() -> Result<(), String> {
    let test = "describe('sum', () => {
  const total = add(1, 2)
  test('adds', () => {
    expect(total).toBe(3)
  })
})
";
    let test = format!("{HEAD}{test}");
    let report = report(&[("test/owner.test.tsx", &test)], ADD, "a + b", "a - b")?;
    assert_eq!(class_of(&report), "exposed", "{report}");
    let related = &report["findings"][0]["related_tests"][0];
    assert_eq!(related["name"], "sum adds", "{report}");
    assert_eq!(related["line"], 5, "no line moves: {report}");
    assert_eq!(related["oracle"], "expect(...).toBe(...)", "{report}");
    Ok(())
}

#[test]
fn a_call_bound_at_file_level_reaches_the_test_that_reads_it() -> Result<(), String> {
    let class =
        sum_class("const total = add(1, 2)\ntest('adds', () => {\n  expect(total).toBe(3)\n})\n")?;
    assert_eq!(class, "exposed");
    Ok(())
}

#[test]
fn a_component_rendered_in_a_describe_body_reaches_its_snapshot() -> Result<(), String> {
    let test = format!(
        "{RENDER_HEAD}
describe('CodeStyle', () => {{
  const wrapper = renderer.create(<CodeStyle />)

  test('renders', () => {{
    const tree = wrapper.toJSON()
    expect(tree).toMatchInlineSnapshot(`<svg><rect width=\"67\" height=\"11\" /></svg>`)
  }})
}})
"
    );
    let report = report(
        &[("test/owner.test.tsx", &test)],
        LOADER,
        "width=\"67\"",
        "width=\"68\"",
    )?;
    assert_eq!(class_of(&report), "exposed", "{report}");
    Ok(())
}

#[test]
fn a_default_import_rendered_under_another_name_is_the_component() -> Result<(), String> {
    let test = format!(
        "{RENDER_HEAD}
test('renders', () => {{
  const tree = renderer.create(<CodeStyle />).toJSON()
  expect(tree).toMatchInlineSnapshot(`<svg><rect width=\"67\" height=\"11\" /></svg>`)
}})
"
    );
    let report = report(
        &[("test/owner.test.tsx", &test)],
        LOADER,
        "width=\"67\"",
        "width=\"68\"",
    )?;
    assert_eq!(class_of(&report), "exposed", "{report}");
    Ok(())
}

#[test]
fn a_copied_value_is_judged_like_one_the_test_computes() -> Result<(), String> {
    for (case, test) in [
        (
            "both versions give the asserted value",
            "const total = add(1, 0)\ntest('adds', () => {\n  expect(total).toBe(1)\n})\n",
        ),
        (
            "smoke assertion",
            "const total = add(1, 2)\ntest('adds', () => {\n  expect(total).toBeTruthy()\n})\n",
        ),
        (
            "the assertion observes something else",
            "const total = add(1, 2)\ntest('adds', () => {\n  const text = String(total)\n  expect('3').toBe('3')\n})\n",
        ),
        (
            "the module is mocked",
            "vi.mock('../src/owner', () => ({ add: () => 3 }))\nconst total = add(1, 2)\ntest('adds', () => {\n  expect(total).toBe(3)\n})\n",
        ),
    ] {
        assert_eq!(sum_class(test)?, "weakly_exposed", "{case}");
    }
    Ok(())
}

#[test]
fn a_value_something_else_can_change_stays_unlinked() -> Result<(), String> {
    for (case, test) in [
        (
            "a hook writes to it",
            "describe('sum', () => {\n  const total: any = add(1, 2)\n  beforeEach(() => {\n    total.v = 3\n  })\n  test('adds', () => {\n    expect(total.v).toBe(3)\n  })\n})\n",
        ),
        (
            "an inner suite binds the name again",
            "describe('sum', () => {\n  const total = add(1, 2)\n  describe('inner', () => {\n    const total = 3\n    test('adds', () => {\n      expect(total).toBe(3)\n    })\n  })\n})\n",
        ),
        (
            "the test is skipped",
            "const total = add(1, 2)\ntest.skip('adds', () => {\n  expect(total).toBe(3)\n})\n",
        ),
    ] {
        assert_eq!(sum_class(test)?, "no_static_path", "{case}");
    }
    Ok(())
}

/// The writing test did use the value. The test after it asserts what that
/// one wrote, so it is not related and nothing is credited.
#[test]
fn a_test_that_reads_what_another_test_wrote_stays_unlinked() -> Result<(), String> {
    let test = format!(
        "{HEAD}const total: any = add(1, 2)
test('sets', () => {{
  total.v = 3
}})
test('adds', () => {{
  expect(total.v).toBe(3)
}})
"
    );
    let report = report(&[("test/owner.test.tsx", &test)], ADD, "a + b", "a - b")?;
    assert_eq!(class_of(&report), "weakly_exposed", "{report}");
    let related = &report["findings"][0]["related_tests"];
    assert_eq!(related.as_array().map(Vec::len), Some(1), "{report}");
    assert_eq!(related[0]["name"], "sets", "{report}");
    Ok(())
}

const RUN: &str = "export function run(cb: (n: number) => unknown) {
  cb(1)
  return 1
}
";

fn callback_class(test: &str) -> Result<String, String> {
    let test = format!("{}{test}", HEAD.replace("{ add }", "{ run }"));
    let report = report(&[("test/owner.test.tsx", &test)], RUN, "cb(1)", "cb(2)")?;
    Ok(class_of(&report).to_string())
}

/// Vitest clears `cb` and the hook empties `seen` before the test, so neither
/// assertion can see the changed argument.
#[test]
fn a_fill_that_is_reset_before_the_test_is_not_credited() -> Result<(), String> {
    for (case, test) in [
        (
            "mock",
            "const cb = vi.fn()\nconst r = run(cb)\ntest('t', () => {\n  expect(r).toBe(1)\n  expect(cb.mock.calls).toEqual([])\n})\n",
        ),
        (
            "mock call count",
            "const cb = vi.fn()\nconst r = run(cb)\ntest('t', () => {\n  expect(r).toBe(1)\n  expect(cb.mock.calls.length).toBe(0)\n})\n",
        ),
        (
            "array",
            "const seen: number[] = []\nconst r = run((n) => seen.push(n))\nbeforeEach(() => {\n  seen.length = 0\n})\ntest('t', () => {\n  expect(r).toBe(1)\n  expect(seen).toEqual([])\n})\n",
        ),
    ] {
        assert_eq!(callback_class(test)?, "no_static_path", "{case}");
    }
    Ok(())
}

/// The control: a test that reads only the result keeps its relation, and the
/// result says nothing about the callback.
#[test]
fn a_test_that_reads_only_the_result_keeps_its_relation() -> Result<(), String> {
    let test =
        "const cb = vi.fn()\nconst r = run(cb)\ntest('t', () => {\n  expect(r).toBe(1)\n})\n";
    assert_eq!(callback_class(test)?, "weakly_exposed");
    let test = format!("{}{test}", HEAD.replace("{ add }", "{ run }"));
    let report = report(
        &[("test/owner.test.tsx", &test)],
        RUN,
        "return 1",
        "return 2",
    )?;
    assert_eq!(class_of(&report), "exposed", "{report}");
    Ok(())
}
