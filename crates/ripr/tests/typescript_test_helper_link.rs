//! #23750: a test that calls a one-expression helper of its own file
//! (`const setUp = (n) => renderHook(() => useCount(n))`) is related to the
//! owner the helper runs. The link names the test and lends no oracle credit:
//! the finding stays unknown. Every helper shape that is not read keeps the
//! reading it had.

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

const IMPORTS: &str = "import { renderHook } from '@testing-library/react';\nimport { useCount } from '../src/count';\nimport { useOther } from '../src/other';\n";

/// The one finding for `useCount`'s changed return under a test file holding
/// `helpers` at the top level and `tests` below them.
fn finding(helpers: &str, tests: &str) -> Result<Value, String> {
    finding_with("", helpers, tests)
}

/// The same with `source_tail` appended to the hook's module.
fn finding_with(source_tail: &str, helpers: &str, tests: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-test-helper-link-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"devDependencies":{"jest":"*","@testing-library/react":"*"}}"#,
    )?;
    write_file(
        root,
        "src/count.ts",
        &format!(
            "export function useCount(n: number) {{\n  return {{ count: n + 2, step: 1 }};\n}}\n{source_tail}"
        ),
    )?;
    write_file(
        root,
        "src/other.ts",
        "export function useOther(n: number) {\n  return { count: n, step: 1 };\n}\n",
    )?;
    write_file(
        root,
        "test/count.test.ts",
        &format!("{IMPORTS}\n{helpers}\n\n{tests}\n"),
    )?;
    write_file(
        root,
        "change.diff",
        "diff --git a/src/count.ts b/src/count.ts\n--- a/src/count.ts\n+++ b/src/count.ts\n@@ -1,3 +1,3 @@\n export function useCount(n: number) {\n-  return { count: n + 1, step: 1 };\n+  return { count: n + 2, step: 1 };\n }\n",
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
            "ripr check exited {}:\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))?;
    assert_eq!(findings.len(), 1, "one changed owner: {report}");
    let finding = findings.first().ok_or("missing finding")?.clone();
    // Fixture construction: the changed line is the hook's return on line 2.
    assert_eq!(finding["probe"]["file"], "src/count.ts", "{finding}");
    assert_eq!(finding["probe"]["line"], 2, "{finding}");
    Ok(finding)
}

/// Names of the related tests, in the order the finding lists them.
fn related(finding: &Value) -> Vec<String> {
    finding["related_tests"]
        .as_array()
        .map(|tests| {
            tests
                .iter()
                .filter_map(|test| test["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

const SET_UP: &str = "const setUp = (n: number) => renderHook(() => useCount(n));";
const THROUGH_SET_UP: &str = "test('counts', () => {\n  const { result } = setUp(1);\n  expect(result.current.count).toBe(2);\n});";

#[test]
fn a_test_that_calls_a_one_expression_helper_is_named_and_earns_no_credit() -> Result<(), String> {
    for helper in [
        SET_UP,
        // Split over two lines, as a formatter leaves a long one.
        "const setUp = (n: number) =>\n  renderHook(() => useCount(n));",
        "const setUp = <T extends number>(n: T) => renderHook(() => useCount(n));",
        // The helper calls the hook itself.
        "const setUp = (n: number) => useCount(n);",
        // A spy on something else does not stand in for the hook.
        "const setUp = (n: number) => renderHook(() => useCount(n));\nconst quiet = () => jest.spyOn(console, 'error').mockImplementation(() => {});",
        // The helper's result is multiplied, spread, chosen.
        "const setUp = (n: number) => renderHook(() => useCount(n));\nconst twice = () => [2 * setUp(1).result.current.count, ...setUp(2).result.all];\nconst either = (on: boolean) => (on ? setUp(1) : setUp(2));",
        // No semicolons, and another declaration right below.
        "const setUp = (n: number) => renderHook(() => useCount(n))\nconst other = () => useOther(1)",
    ] {
        let finding = finding(helper, THROUGH_SET_UP)?;
        assert_eq!(related(&finding), ["counts"], "{helper}: {finding}");
        // The exact assertion sits behind the helper: no credit, no gap.
        assert_eq!(finding["classification"], "static_unknown", "{helper}");
        assert_eq!(
            finding["stop_reasons"],
            serde_json::json!(["transitive_reach_unresolved"]),
            "{helper}: {finding}"
        );
        let missing = finding["missing"][0].as_str().unwrap_or_default();
        assert!(
            missing.contains(
                "1 test(s) in `test/count.test.ts` call a helper of their own file that leads to it"
            ) && missing.contains("`counts` (test/count.test.ts:"),
            "{helper}: {missing}"
        );
    }
    Ok(())
}

/// A call that names type arguments is a call of the helper.
#[test]
fn a_helper_called_with_type_arguments_links_the_test() -> Result<(), String> {
    for call in [
        "setUp<1 | 2>(1)",
        // An object type holds `;` between its members.
        "setUp<{ a: string; b?: Array<number> } | 1>(1)",
        "setUp<(n: number) => void>(1)",
    ] {
        let finding = finding(
            "const setUp = <T,>(n: T) => renderHook(() => useCount(1));",
            &format!(
                "test('counts', () => {{\n  const {{ result }} = {call};\n  expect(result.current.count).toBe(2);\n}});"
            ),
        )?;
        assert_eq!(related(&finding), ["counts"], "{call}: {finding}");
        assert_eq!(finding["classification"], "static_unknown", "{call}");
    }
    Ok(())
}

#[test]
fn every_test_that_calls_the_helper_is_linked_and_no_other() -> Result<(), String> {
    let tests = format!(
        "{THROUGH_SET_UP}\n\ntest('again', () => {{\n  expect(setUp(2).result.current.count).toBe(3);\n}});\n\ntest('elsewhere', () => {{\n  expect(useOther(1).count).toBe(1);\n}});"
    );
    let finding = finding(SET_UP, &tests)?;
    let mut names = related(&finding);
    names.sort();
    assert_eq!(names, ["again", "counts"], "{finding}");
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    Ok(())
}

/// The reading without the link: no related test.
#[test]
fn a_helper_that_is_not_one_expression_over_the_owner_links_nothing() -> Result<(), String> {
    for (helper, tests) in [
        // A block body can do anything before it returns.
        (
            "const setUp = (n: number) => {\n  return renderHook(() => useCount(n));\n};",
            THROUGH_SET_UP,
        ),
        // Declared twice: which one the test calls is not read.
        (
            "const setUp = (n: number) => renderHook(() => useCount(n));\nconst setUp = (n: number) => renderHook(() => useOther(n));",
            THROUGH_SET_UP,
        ),
        // The helper runs another hook.
        (
            "const setUp = (n: number) => renderHook(() => useOther(n));",
            THROUGH_SET_UP,
        ),
        // The test does not call the helper.
        (
            SET_UP,
            "test('counts', () => {\n  const { result } = renderHook(() => useOther(1));\n  expect(result.current.count).toBe(1);\n});",
        ),
        // The test binds the name itself.
        (
            SET_UP,
            "test('counts', () => {\n  const setUp = (n: number) => renderHook(() => useOther(n));\n  const { result } = setUp(1);\n  expect(result.current.count).toBe(1);\n});",
        ),
        // A member of another object has the helper's name.
        (
            SET_UP,
            "test('counts', () => {\n  const kit = { setUp: (n: number) => renderHook(() => useOther(n)) };\n  const { result } = kit.setUp(1);\n  expect(result.current.count).toBe(1);\n});",
        ),
        // Without semicolons the helper ends where its expression ends: the
        // hook in the next declaration is not the helper's.
        (
            "const setUp = (n: number) => renderHook(() => useOther(n))\nconst later = () => useCount(1)",
            "test('counts', () => {\n  const { result } = setUp(1);\n  expect(result.current.count).toBe(1);\n  later;\n});",
        ),
        // A parameter of the helper has the hook's name.
        (
            "const setUp = (useCount: (n: number) => { count: number }) => useCount(1);",
            "test('counts', () => {\n  expect(setUp(useOther).count).toBe(1);\n});",
        ),
        // The hook is named in a type only.
        (
            "const setUp = (n: number) => useOther(n) as ReturnType<typeof useCount>;",
            "test('counts', () => {\n  expect(setUp(1).count).toBe(1);\n});",
        ),
        // The hook is passed on, not called.
        (
            "const setUp = (n: number) => [n].map(useCount);",
            "test('counts', () => {\n  expect(setUp(1).length).toBe(1);\n});",
        ),
        // `let`, `function` and a helper inside `describe` are not read.
        (
            "let setUp = (n: number) => renderHook(() => useCount(n));",
            THROUGH_SET_UP,
        ),
        (
            "function setUp(n: number) {\n  return renderHook(() => useCount(n));\n}",
            THROUGH_SET_UP,
        ),
        (
            "",
            "describe('group', () => {\n  const setUp = (n: number) => renderHook(() => useCount(n));\n  test('counts', () => {\n    const { result } = setUp(1);\n    expect(result.current.count).toBe(2);\n  });\n});",
        ),
        // The file uses the helper's name another way: compared, passed on,
        // as a method of an object, bound again by a destructuring.
        (
            SET_UP,
            "test('counts', () => {\n  expect(setUp < 2).toBe(false);\n});",
        ),
        (
            SET_UP,
            "test('counts', () => {\n  const all = [1].map(setUp);\n  const { result } = setUp(1);\n  expect(result.current.count).toBe(2);\n});",
        ),
        (
            SET_UP,
            "test('counts', () => {\n  const kit = { setUp() { return 1; } };\n  expect(kit.setUp()).toBe(1);\n});",
        ),
        (
            SET_UP,
            "test('counts', async () => {\n  const { setUp } = await import('../src/other');\n  expect(setUp(1)).toBe(1);\n});",
        ),
        // The file mocks the hook's module, so the helper runs a stand-in.
        (
            "jest.mock('../src/count');\nconst setUp = (n: number) => renderHook(() => useCount(n));",
            THROUGH_SET_UP,
        ),
        // A method of an object is defined with the helper's name and the
        // helper is never called.
        (
            SET_UP,
            "test('counts', () => {\n  const kit = { setUp() { return 1; } };\n  expect(kit).toBeDefined();\n});",
        ),
        // The helper spells the hook's call in a string, a template, a
        // pattern.
        (
            "const setUp = (n: number) => 'useCount(1)' + n;",
            "test('counts', () => {\n  expect(setUp(1)).toBe('useCount(1)1');\n});",
        ),
        (
            "const setUp = (n: number) => `useCount(${n})`;",
            "test('counts', () => {\n  expect(setUp(1)).toBe('useCount(1)');\n});",
        ),
        (
            "const setUp = (text: string) => /useCount(1)/.test(text);",
            "test('counts', () => {\n  expect(setUp('a')).toBe(false);\n});",
        ),
        // Something inside the helper binds the hook's name.
        (
            "const setUp = (n: number) => ((useCount: typeof useOther) => useCount(n))(useOther);",
            "test('counts', () => {\n  expect(setUp(1).count).toBe(1);\n});",
        ),
        (
            "const setUp = (n: number) => [useOther].map((useCount) => useCount(n));",
            "test('counts', () => {\n  expect(setUp(1).length).toBe(1);\n});",
        ),
        // A method or a member with the hook's name is not the hook.
        (
            "const setUp = (n: number) => ({ useCount() { return n; } }).useCount();",
            "test('counts', () => {\n  expect(setUp(1)).toBe(1);\n});",
        ),
        // An `async` helper is not read.
        (
            "const setUp = async (n: number) => renderHook(() => useCount(n));",
            "test('counts', async () => {\n  const { result } = await setUp(1);\n  expect(result.current.count).toBe(2);\n});",
        ),
        // The file spies on the hook's module: the spy may stand in for it.
        (
            "import * as hooks from '../src/count';\nconst setUp = (n: number) => renderHook(() => useCount(n));",
            "test('counts', () => {\n  jest.spyOn(hooks, 'useCount').mockReturnValue({ count: 2, step: 1 });\n  const { result } = setUp(1);\n  expect(result.current.count).toBe(2);\n});",
        ),
        // A spy whose object is not read may stand in for the hook.
        (
            SET_UP,
            "test('counts', () => {\n  jest.spyOn(require('../src/count'), 'useCount').mockReturnValue({ count: 2, step: 1 });\n  expect(setUp(1).result.current.count).toBe(2);\n});",
        ),
        (
            "import * as hooks from '../src/count';\nconst all = hooks;\nconst setUp = (n: number) => renderHook(() => useCount(n));",
            "test('counts', () => {\n  vi.spyOn<any, any>(all, 'useCount').mockReturnValue({ count: 2, step: 1 });\n  expect(setUp(1).result.current.count).toBe(2);\n});",
        ),
        (
            "import * as hooks from '../src/count';\nconst setUp = (n: number) => renderHook(() => useCount(n));",
            "test('counts', () => {\n  jest.replaceProperty(hooks, 'useCount', () => ({ count: 2, step: 1 }));\n  expect(setUp(1).result.current.count).toBe(2);\n});",
        ),
        (
            "import * as hooks from '../src/count';\nconst setUp = (n: number) => renderHook(() => useCount(n));",
            "test('counts', () => {\n  (hooks as any).useCount = () => ({ count: 2, step: 1 });\n  expect(setUp(1).result.current.count).toBe(2);\n});",
        ),
        // A method with a return type carries the helper's name; the helper
        // is never called.
        (
            SET_UP,
            "test('counts', () => {\n  const kit = { setUp(): number { return 1; } };\n  expect(kit).toBeDefined();\n});",
        ),
        // The name only appears in a string.
        (
            SET_UP,
            "test('counts', () => {\n  const label = 'setUp(1)';\n  expect(useOther(1).count).toBe(1);\n});",
        ),
    ] {
        let finding = finding(helper, tests)?;
        assert!(related(&finding).is_empty(), "{helper}\n{tests}\n{finding}");
        let missing = finding["missing"][0].as_str().unwrap_or_default();
        assert!(
            !missing.contains("through a helper of their own file"),
            "{missing}"
        );
    }
    Ok(())
}

/// A test that calls the hook itself keeps its reading beside helper tests.
#[test]
fn a_direct_test_keeps_its_reading_beside_a_helper_test() -> Result<(), String> {
    let direct = "test('direct', () => {\n  expect(useCount(1).count).toBe(2);\n});";
    let alone = finding("", direct)?;
    let beside = finding(SET_UP, &format!("{direct}\n\n{THROUGH_SET_UP}"))?;
    assert_eq!(alone["classification"], "exposed", "{alone}");
    assert_eq!(
        beside["classification"], alone["classification"],
        "{beside}"
    );
    assert_eq!(related(&beside), ["direct"], "{beside}");
    Ok(())
}

/// Beside a test that names the hook without calling it in a shape ripr
/// reads, the helper test is listed and the finding still earns no credit.
#[test]
fn a_helper_test_beside_another_heuristic_link_earns_no_credit() -> Result<(), String> {
    let named = "test('useCount is a function', () => {\n  const hook = useCount;\n  expect(typeof hook).toBe('function');\n});";
    let alone = finding("", named)?;
    let beside = finding(SET_UP, &format!("{named}\n\n{THROUGH_SET_UP}"))?;
    assert_ne!(alone["classification"], "exposed", "{alone}");
    assert_eq!(
        beside["classification"], alone["classification"],
        "{beside}"
    );
    assert!(related(&beside).contains(&"counts".to_string()), "{beside}");
    Ok(())
}

/// A default import and a renamed import are the hook under another name; a
/// namespace import is not read.
#[test]
fn the_helper_names_the_hook_by_its_import() -> Result<(), String> {
    let renamed = finding(
        "import { useCount as useIt } from '../src/count';\nconst setUp = (n: number) => renderHook(() => useIt(n));",
        THROUGH_SET_UP,
    )?;
    assert_eq!(related(&renamed), ["counts"], "{renamed}");
    let namespace = finding(
        "import * as hooks from '../src/count';\nconst setUp = (n: number) => renderHook(() => hooks.useCount(n));",
        THROUGH_SET_UP,
    )?;
    assert!(related(&namespace).is_empty(), "{namespace}");
    Ok(())
}

/// Beside a call of a default object's member, which already reads unknown,
/// the helper link changes nothing: no gap is claimed.
#[test]
fn a_helper_test_beside_an_unresolved_object_call_stays_unknown() -> Result<(), String> {
    let finding = finding_with(
        "export default { useCount };\n",
        "import api from '../src/count';\nconst setUp = (n: number) => renderHook(() => useCount(n));",
        "test('helper', () => {\n  expect(setUp(1).result.current.count).toBe(3);\n});\ntest('member', () => {\n  globalThis.kept = api;\n  expect(api.useCount(1).count).toBe(3);\n});",
    )?;
    assert_eq!(related(&finding), ["helper", "member"], "{finding}");
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    assert_eq!(
        finding["stop_reasons"],
        serde_json::json!(["transitive_reach_unresolved"]),
        "{finding}"
    );
    Ok(())
}

/// The one finding for the changed line of a component `Price` under a test
/// file holding `helpers` at the top level and `tests` below them.
fn component_finding(helpers: &str, tests: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-test-helper-link-render-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"devDependencies":{"vitest":"*","@testing-library/react":"*","@testing-library/jest-dom":"*"}}"#,
    )?;
    write_file(
        root,
        "src/Price.tsx",
        "export function Price({ value }: { value: number }) {\n  return <span>{value * 2}</span>;\n}\n",
    )?;
    write_file(
        root,
        "test/Price.test.tsx",
        &format!(
            "import {{ render, screen }} from '@testing-library/react';\nimport {{ test, expect }} from 'vitest';\nimport {{ Price }} from '../src/Price';\n\n{helpers}\n\n{tests}\n"
        ),
    )?;
    write_file(
        root,
        "change.diff",
        "diff --git a/src/Price.tsx b/src/Price.tsx\n--- a/src/Price.tsx\n+++ b/src/Price.tsx\n@@ -1,3 +1,3 @@\n export function Price({ value }: { value: number }) {\n-  return <span>{value * 3}</span>;\n+  return <span>{value * 2}</span>;\n }\n",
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
            "ripr check exited {}:\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))?;
    assert_eq!(findings.len(), 1, "one changed owner: {report}");
    let finding = findings.first().ok_or("missing finding")?.clone();
    // Fixture construction: the changed line is the component's return.
    assert_eq!(finding["probe"]["file"], "src/Price.tsx", "{finding}");
    assert_eq!(finding["probe"]["line"], 2, "{finding}");
    Ok(finding)
}

/// A helper-linked test that renders what the helper returns is named only:
/// its page is not worked out (RIPR-SPEC-0471), so the finding is not
/// `exposed` by it, alone or beside a test linked another way.
#[test]
fn a_helper_test_that_renders_the_component_earns_no_credit() -> Result<(), String> {
    let named = "test('is a component', () => {\n  expect(typeof Price).toBe('function');\n});";
    let beside_nothing = component_finding("", named)?;
    assert_ne!(
        beside_nothing["classification"], "exposed",
        "{beside_nothing}"
    );
    // Fixture construction: the same test with a direct render is worked out,
    // so the cases below would be read if the link lent its test.
    let direct = component_finding(
        "",
        "test('shows', () => {\n  render(Price({ value: 1 }));\n  expect(screen.getByText('2')).toBeInTheDocument();\n});",
    )?;
    assert_eq!(direct["classification"], "exposed", "{direct}");
    for helper in [
        "const setUp = (v: number) => Price({ value: v });",
        "const setUp = (v: number) => <div>{Price({ value: v })}</div>;",
    ] {
        for shown in [
            "test('shows', () => {\n  render(setUp(1));\n  expect(screen.getByText('2')).toBeInTheDocument();\n});",
            "test('shows', () => {\n  const { container } = render(setUp(1));\n  expect(container.textContent).toBe('2');\n});",
        ] {
            let alone = component_finding(helper, shown)?;
            assert_eq!(related(&alone), ["shows"], "{helper} {shown}: {alone}");
            assert_eq!(
                alone["classification"], "static_unknown",
                "{helper} {shown}: {alone}"
            );
            assert_eq!(
                alone["stop_reasons"],
                serde_json::json!(["transitive_reach_unresolved"]),
                "{helper} {shown}: {alone}"
            );
            let beside = component_finding(helper, &format!("{shown}\n\n{named}"))?;
            assert_eq!(
                beside["classification"], beside_nothing["classification"],
                "{helper} {shown}: {beside}"
            );
        }
    }
    Ok(())
}
