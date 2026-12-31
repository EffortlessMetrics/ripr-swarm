//! RIPR-SPEC-0243 rule 30 / #21694: `result.current` of a Testing Library
//! `renderHook` whose callback is one hook call reads that call's value, so
//! an exact assertion on it observes a changed return value as the direct
//! call does. Every shape the test does not prove keeps its own reading.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A hook whose one-line return changes from `old` to `new`.
#[derive(Clone, Copy)]
struct Hook {
    parameters: &'static str,
    old: &'static str,
    new: &'static str,
    /// The call a test makes, and what an exact assertion expects of it.
    call: &'static str,
    access: &'static str,
    expected: &'static str,
    family: &'static str,
}

const MEMBER: Hook = Hook {
    parameters: "",
    old: "return { label: 'yes', count: 1 };",
    new: "return { label: 'yep', count: 1 };",
    call: "useLabel()",
    access: ".label",
    expected: "'yes'",
    family: "field_construction",
};

const PRIMITIVE: Hook = Hook {
    parameters: "",
    old: "return 'yes';",
    new: "return 'yep';",
    call: "useLabel()",
    access: "",
    expected: "'yes'",
    family: "return_value",
};

const COMPUTED: Hook = Hook {
    parameters: "text: string",
    old: "return text.toUpperCase();",
    new: "return text.toLowerCase();",
    call: "useLabel('a')",
    access: "",
    expected: "'A'",
    family: "return_value",
};

/// A hook whose changed arm is not the one a `true` argument takes.
const UNTAKEN_ARM: Hook = Hook {
    parameters: "open: boolean",
    old: "return { label: open ? 'open' : 'closed', count: 1 };",
    new: "return { label: open ? 'open' : 'shut', count: 1 };",
    call: "useLabel(true)",
    access: ".label",
    expected: "'open'",
    family: "field_construction",
};

/// A hook whose changed boundary a far argument does not sit on.
const BOUNDARY: Hook = Hook {
    parameters: "n: number",
    old: "return { label: n > 5 ? 'big' : 'small', count: 1 };",
    new: "return { label: n >= 5 ? 'big' : 'small', count: 1 };",
    call: "useLabel(1)",
    access: ".label",
    expected: "'small'",
    family: "field_construction",
};

/// A hook whose changed rounding mode a whole argument does not tell apart.
const ROUNDING: Hook = Hook {
    parameters: "x: number",
    old: "return { label: Math.round(x), count: 1 };",
    new: "return { label: Math.floor(x), count: 1 };",
    call: "useLabel(2)",
    access: ".label",
    expected: "2",
    family: "field_construction",
};

const HOOKS: [Hook; 3] = [MEMBER, PRIMITIVE, COMPUTED];

const TESTING_LIBRARY: &str = "import { act, renderHook } from '@testing-library/react';";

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

impl Workspace {
    /// `hook` after its edit, one test file (`header` then one test holding
    /// `body`) and the diff of the edit.
    fn new(hook: Hook, header: &str, body: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
        let root = parent.join(format!(
            "ripr-ts-render-hook-result-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
        let workspace = Self(root);
        let root = &workspace.0;
        let Hook {
            parameters,
            old,
            new,
            ..
        } = hook;
        write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
        write_file(
            root,
            "package.json",
            r#"{"devDependencies":{"jest":"*","@testing-library/react":"*"}}"#,
        )?;
        write_file(
            root,
            "src/label.ts",
            &format!("export function useLabel({parameters}) {{\n  {new}\n}}\n"),
        )?;
        write_file(
            root,
            "src/other.ts",
            "export function useOther(): any {\n  return { label: 'yes', count: 1 };\n}\n",
        )?;
        write_file(
            root,
            "src/test-utils.ts",
            "export function renderHook(callback: () => any): any {\n  return { result: { current: { label: 'yes' } } };\n}\n",
        )?;
        write_file(
            root,
            "test/label.test.ts",
            &format!(
                "{header}\nimport {{ useLabel }} from '../src/label';\nimport {{ useOther }} from '../src/other';\n\ntest('label', () => {{\n{body}\n}});\n"
            ),
        )?;
        write_file(
            root,
            "change.diff",
            &format!(
                "diff --git a/src/label.ts b/src/label.ts\n--- a/src/label.ts\n+++ b/src/label.ts\n@@ -1,3 +1,3 @@\n export function useLabel({parameters}) {{\n-  {old}\n+  {new}\n }}\n"
            ),
        )?;
        Ok(workspace)
    }

    /// The class of the one finding, wherever its owner file sits.
    fn only_class(&self) -> Result<String, String> {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--quiet", "--format", "json", "--root"])
            .arg(&self.0)
            .arg("--diff")
            .arg(self.0.join("change.diff"))
            .output()
            .map_err(|error| format!("spawn ripr check: {error}"))?;
        let report: Value =
            serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
        let findings = report["findings"]
            .as_array()
            .ok_or_else(|| format!("missing findings: {report}"))?;
        assert_eq!(findings.len(), 1, "one changed owner: {report}");
        assert_eq!(
            findings[0]["related_tests"][0]["name"], "label",
            "the test relates to the hook: {report}"
        );
        findings[0]["classification"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("missing class: {report}"))
    }

    fn class(&self, hook: Hook) -> Result<String, String> {
        self.class_of(hook, "label")
    }

    /// The class of the one finding, whose related test is named `test_name`.
    fn class_of(&self, hook: Hook, test_name: &str) -> Result<String, String> {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--quiet", "--format", "json", "--root"])
            .arg(&self.0)
            .arg("--diff")
            .arg(self.0.join("change.diff"))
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
        let finding = findings.first().ok_or("missing finding")?;
        // Fixture construction: the changed line is the hook's return on
        // line 2, and the one test is related to the hook.
        assert_eq!(finding["probe"]["family"], hook.family, "{finding}");
        assert_eq!(finding["probe"]["file"], "src/label.ts", "{finding}");
        assert_eq!(finding["probe"]["line"], 2, "{finding}");
        assert_eq!(
            finding["related_tests"][0]["name"], test_name,
            "the test relates to the hook: {finding}"
        );
        finding["classification"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("missing class: {finding}"))
    }
}

/// The class of `hook`'s edit under a Testing Library test holding `body`.
fn class_for(hook: Hook, body: &str) -> Result<String, String> {
    Workspace::new(hook, TESTING_LIBRARY, body)?.class(hook)
}

/// `template` with `CALL`, `ACCESS` and `EXPECTED` filled in for `hook`.
fn fill(hook: Hook, template: &str) -> String {
    template
        .replace("CALL", hook.call)
        .replace("ACCESS", hook.access)
        .replace("EXPECTED", hook.expected)
}

#[test]
fn an_exact_assertion_on_result_current_observes_the_changed_return() -> Result<(), String> {
    for hook in HOOKS {
        for template in [
            "  const { result } = renderHook(() => CALL);\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result: hook } = renderHook(() => CALL);\n  expect(hook.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL, { wrapper: undefined });\n  expect(result.currentACCESS).toEqual(EXPECTED);",
            "  const view = renderHook(() => CALL);\n  expect(view.result.currentACCESS).toBe(EXPECTED);",
            // A no-break space before the bound name is read without a
            // byte-offset slip.
            "  const\u{a0}view = renderHook(() => CALL);\n  expect(view.result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  expect(result.current).toBeDefined();\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const note = 'h\u{e9}llo'; // caf\u{e9}\n  const { result } = renderHook(() => CALL);\n  expect(result.currentACCESS).toBe(EXPECTED);",
        ] {
            let body = fill(hook, template);
            assert_eq!(class_for(hook, &body)?, "exposed", "{body}");
        }
    }
    Ok(())
}

/// A direct call models the value the render returned. A test that can
/// change the hook's state between the render and the assertion (a returned
/// function called, `act`, a rerender, a builtin setter, timers) keeps its
/// own reading.
#[test]
fn a_value_the_test_can_change_after_the_render_keeps_its_reading() -> Result<(), String> {
    for step in [
        "result.current.reset();",
        "result.current[1]();",
        "act(() => { result.current.reset(); });",
        "result.current.setTime(0);",
        "act(() => { jest.advanceTimersByTime(1000); });",
        "waitFor(() => undefined);",
        "jest.runAllTimers();",
    ] {
        let body = format!(
            "  const {{ result }} = renderHook(() => useLabel());\n  {step}\n  expect(result.current.label).toBe('yes');"
        );
        assert_ne!(class_for(MEMBER, &body)?, "exposed", "{body}");
    }
    for body in [
        "  const { result, rerender } = renderHook(() => useLabel());\n  rerender();\n  expect(result.current.label).toBe('yes');",
        "  const view = renderHook(() => useLabel());\n  view.rerender();\n  expect(view.result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(result.current.label).toBe('yes'); result.current.reset();",
        // A statement hidden on the render line or inside an assertion line.
        "  const { result, rerender } = renderHook(() => useLabel()); useOther().label = 'x'; rerender();\n  expect(result.current.label).toBe('yes');",
        "  const { result, rerender } = renderHook(() => useLabel());\n  expect(rerender()).toBeUndefined();\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(() => (useOther().label = 'x')).not.toThrow();\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(1).toBe(1), (useOther().label = 'x');\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(1)\n    .toBe((useOther().label = 'x', 1));\n  expect(result.current.label).toBe('yes');",
        // A call inside an assertion line can drive the hook.
        "  const { result } = renderHook(() => useLabel());\n  expect(act(useOther)).toBeDefined();\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(1).toBe(1), act(useOther);\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(1)\n    .toBe(1), act(useOther);\n  expect(result.current.label).toBe('yes');",
        // A call inside a matcher's argument can drive it too (#23026).
        "  const { result } = renderHook(() => useLabel());\n  expect(1).toBe((act(useOther), 1));\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(1)\n    .toBe((act(useOther), 1));\n  expect(result.current.label).toBe('yes');",
        // The same call with its chain split over lines, and code that
        // runs with no call parentheses of its own.
        "  const { result } = renderHook(() => useLabel());\n  expect(1).toBeDefined(jest\n    .runAllTimers());\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(1)\n    .toBeDefined(act\n    .call(null, useOther));\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(1).toBe(1) || act(useOther);\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(1).toBe(1) && useOther();\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(1).toBeDefined(new useOther);\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(1).toBeDefined(useOther`x`);\n  expect(result.current.label).toBe('yes');",
        // `toThrow` calls what `expect` was handed, and `<<=` assigns.
        "  const { result } = renderHook(() => useLabel());\n  expect(result.current.reset).not.toThrow();\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(useOther).not.toThrow();\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(useOther().count <<= 1).toBe(2);\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(result.current.reset).rejects.toBe(1);\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(result.current.reset).to.not.throw();\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(useOther).not. toThrow();\n  expect(result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(result.current.label).not.satisfies(Boolean);\n  expect(result.current.label).toBe('yes');",
        // No asserted read of the value at all.
        "  const { result } = renderHook(() => useLabel());\n  expect(1).toBe(1);",
    ] {
        assert_ne!(class_for(MEMBER, body)?, "exposed", "{body}");
    }
    Ok(())
}

#[test]
fn the_hooks_package_spelling_reads_the_same() -> Result<(), String> {
    let body = fill(
        MEMBER,
        "  const { result } = renderHook(() => CALL);\n  expect(result.currentACCESS).toBe(EXPECTED);",
    );
    for header in [
        "import { renderHook } from '@testing-library/react-hooks';",
        "import { renderHook } from '@testing-library/react-native';",
    ] {
        let class = Workspace::new(MEMBER, header, &body)?.class(MEMBER)?;
        assert_eq!(class, "exposed", "{header}");
    }
    Ok(())
}

/// The rewrite hands every rule the direct call, so a read the direct
/// spelling does not credit is not credited through `result.current` either.
#[test]
fn result_current_reads_exactly_as_the_direct_call_does() -> Result<(), String> {
    for (direct, rendered) in [
        // A sibling field of the returned literal.
        (
            "  expect(useLabel().count).toBe(1);",
            "  const { result } = renderHook(() => useLabel());\n  expect(result.current.count).toBe(1);",
        ),
        // A truthiness check.
        (
            "  expect(useLabel().label).toBeTruthy();",
            "  const { result } = renderHook(() => useLabel());\n  expect(result.current.label).toBeTruthy();",
        ),
    ] {
        let direct_class = class_for(MEMBER, direct)?;
        let rendered_class = class_for(MEMBER, rendered)?;
        assert_eq!(rendered_class, direct_class, "{rendered}");
    }
    // The rules that read a call's arguments see the hook call too, so a
    // literal argument that takes the unchanged arm reads as it does for
    // the direct call.
    let direct = class_for(UNTAKEN_ARM, "  expect(useLabel(true).label).toBe('open');")?;
    let rendered = class_for(
        UNTAKEN_ARM,
        "  const { result } = renderHook(() => useLabel(true));\n  expect(result.current.label).toBe('open');",
    )?;
    assert_eq!(rendered, direct, "the untaken arm");
    // So do the rules that find the test's text in its file: an argument
    // off the changed boundary, and a whole number under a changed rounding
    // mode, are not credited in either spelling.
    for hook in [BOUNDARY, ROUNDING] {
        let template = "  expect(CALLACCESS).toBe(EXPECTED);";
        let direct = class_for(hook, &fill(hook, template))?;
        assert_ne!(direct, "exposed", "the direct control for {}", hook.old);
        let rendered = "  const { result } = renderHook(() => CALL);\n  expect(result.currentACCESS).toBe(EXPECTED);";
        assert_eq!(
            class_for(hook, &fill(hook, rendered))?,
            direct,
            "{}",
            hook.old
        );
        let view = "  const view = renderHook(() => CALL);\n  expect(view.result.currentACCESS).toBe(EXPECTED);";
        assert_eq!(class_for(hook, &fill(hook, view))?, direct, "{}", hook.old);
        // A rendered test of another hook in the same file changes nothing
        // for a test that calls the hook directly.
        let beside = "  expect(CALLACCESS).toBe(EXPECTED);\n});\n\ntest('unrelated', () => {\n  const { result } = renderHook(() => useOther());\n  expect(result.current).toBeDefined();";
        assert_eq!(
            class_for(hook, &fill(hook, beside))?,
            direct,
            "{}",
            hook.old
        );
    }
    // Comparing the hook with itself tells nothing in either spelling: a
    // second call of the hook keeps the test as written.
    for (direct, rendered) in [
        (
            "  expect(useLabel('a')).toBe(useLabel('a'));",
            "  const { result } = renderHook(() => useLabel('a'));\n  expect(result.current).toBe(useLabel('a'));",
        ),
        (
            "  const e = useLabel('a');\n  expect(useLabel('a')).toBe(e);",
            "  const e = useLabel('a');\n  const { result } = renderHook(() => useLabel('a'));\n  expect(result.current).toBe(e);",
        ),
    ] {
        assert_ne!(class_for(COMPUTED, direct)?, "exposed", "{direct}");
        assert_ne!(class_for(COMPUTED, rendered)?, "exposed", "{rendered}");
    }
    let direct = "  expect(useLabel().label).toEqual(useLabel().label);";
    assert_ne!(class_for(MEMBER, direct)?, "exposed", "{direct}");
    for rendered in [
        "  const { result } = renderHook(() => useLabel());\n  expect(result.current.label).toEqual(useLabel().label);",
        // An expected value the test computes keeps the test as written.
        "  const expected = useOther().label;\n  const { result } = renderHook(() => useLabel());\n  expect(result.current.label).toBe(expected);",
    ] {
        assert_ne!(class_for(MEMBER, rendered)?, "exposed", "{rendered}");
    }
    // The first two are reads no rule credits in either spelling.
    for body in [
        "  const { result } = renderHook(() => useLabel());\n  expect(result.current.count).toBe(1);",
        "  const { result } = renderHook(() => useLabel());\n  expect(result.current.label).toBeTruthy();",
    ] {
        assert_ne!(class_for(MEMBER, body)?, "exposed", "{body}");
    }
    Ok(())
}

#[test]
fn a_result_the_test_does_not_prove_keeps_its_reading() -> Result<(), String> {
    for hook in HOOKS {
        for template in [
            // The callback renders another hook; the owner call is elsewhere.
            "  const { result } = renderHook(() => useOther());\n  CALL;\n  expect(result.currentACCESS).toBe(EXPECTED);",
            // The callback collapses, wraps or post-processes the hook value.
            "  const { result } = renderHook(() => !!CALL);\n  expect(result.current).toBe(true);",
            "  const { result } = renderHook(() => [CALL, useOther()][1]);\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL || useOther());\n  expect(result.currentACCESS).toBe(EXPECTED);",
            // A block body can return anything.
            "  const { result } = renderHook(() => { CALL; return useOther(); });\n  expect(result.currentACCESS).toBe(EXPECTED);",
            // A callback with parameters takes its inputs from elsewhere.
            "  const { result } = renderHook((props: any) => CALL, { initialProps: {} });\n  expect(result.currentACCESS).toBe(EXPECTED);",
            // The bound name is rebound, shadowed, written or handed off.
            "  let { result } = renderHook(() => CALL);\n  result = { current: useOther() } as any;\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  {\n    const result = { current: useOther() };\n    expect(result.currentACCESS).toBe(EXPECTED);\n  }",
            "  const { result } = renderHook(() => CALL);\n  (result as any).current = useOther();\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  Object.assign(result, { current: useOther() });\n  expect(result.currentACCESS).toBe(EXPECTED);",
            // Two renders: which one a name reads is not established.
            "  const { result } = renderHook(() => CALL);\n  const other = renderHook(() => useOther());\n  expect(other.result.currentACCESS).toBe(EXPECTED);\n  expect(result.current).toBeDefined();",
            // Another object's `result` member, and a member other than `current`.
            "  const { result } = renderHook(() => CALL);\n  const box = { result: { current: useOther() } };\n  expect(box.result.currentACCESS).toBe(EXPECTED);\n  expect(result.current).toBeDefined();",
            // A write through `current`, in every spelling, and an alias,
            // a destructure or a handed-off value that could carry one.
            "  const { result } = renderHook(() => CALL);\n  (result.current as any).label = EXPECTED;\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  result.current['label'] = EXPECTED;\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  result.current!.label = EXPECTED;\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  result.current.label = EXPECTED;\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  Object.assign(result.current, { label: EXPECTED });\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  const current: any = result.current;\n  current.label = EXPECTED;\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  const { label }: any = result.current;\n  expect(result.currentACCESS).toBe(EXPECTED);\n  expect(label).toBeDefined();",
            "  const { result } = renderHook(() => CALL);\n  [(result.current as any).label] = [EXPECTED];\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  (result.current as any).label.items.splice(0, 1, EXPECTED);\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const view = renderHook(() => CALL);\n  (view.result.current as any).label = EXPECTED;\n  expect(view.result.currentACCESS).toBe(EXPECTED);",
            // An asserted expression that is more than a read of the value.
            "  const { result } = renderHook(() => CALL);\n  expect((result.current as any).label = EXPECTED).toBe(EXPECTED);\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  expect(result.current.label = EXPECTED).toBe(EXPECTED);\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  expect(result.current.items.splice(0, 1, EXPECTED)).toBeDefined();\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  expect(result.current.valueOf().label = EXPECTED).toBe(EXPECTED);\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  expect(result.currentACCESS === EXPECTED).toBe(true);",
            // A builtin method that writes its receiver is not a function
            // the hook returned.
            "  const { result } = renderHook(() => CALL);\n  result.current.splice(0, 1, EXPECTED);\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  result.current.fill(EXPECTED);\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  result.current.set('label', EXPECTED);\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  result.current.valueOf().label = EXPECTED;\n  expect(result.currentACCESS).toBe(EXPECTED);",
            "  const { result } = renderHook(() => CALL);\n  result.current.__defineGetter__('label', () => EXPECTED);\n  expect(result.currentACCESS).toBe(EXPECTED);",
            // A matcher that runs the test's own function on the value.
            "  const { result } = renderHook(() => CALL);\n  expect(result.current).toSatisfy((value: any) => { value.label = EXPECTED; return true; });\n  expect(result.currentACCESS).toBe(EXPECTED);",
            // A member named `expect` is not the assertion entry.
            "  const { result } = renderHook(() => CALL);\n  const helper: any = { expect: (value: any) => { value.label = EXPECTED; } };\n  helper. expect(result.current);\n  expect(result.currentACCESS).toBe(EXPECTED);",
            // A callback whose call spans lines keeps the test's own text.
            "  const { result } = renderHook(() => useLabel(\n  ));\n  expect(result.currentACCESS).toBe(EXPECTED);",
            // A rest binding of the same name in an inner block.
            "  const { result } = renderHook(() => CALL);\n  {\n    const { x, ...result }: any = { x: 1, current: useOther() };\n    expect(result.currentACCESS).toBe(EXPECTED);\n  }",
            // Not bound by a declaration of the test body.
            "  const holder: any = {};\n  holder.result = renderHook(() => CALL).result;\n  expect(holder.result.currentACCESS).toBe(EXPECTED);",
        ] {
            let body = fill(hook, template);
            assert_ne!(class_for(hook, &body)?, "exposed", "{body}");
        }
    }
    Ok(())
}

#[test]
fn a_render_hook_that_is_not_testing_librarys_keeps_its_reading() -> Result<(), String> {
    let body = fill(
        MEMBER,
        "  const { result } = renderHook(() => CALL);\n  expect(result.currentACCESS).toBe(EXPECTED);",
    );
    for header in [
        // A project wrapper of the same name promises nothing.
        "import { renderHook } from '../src/test-utils';",
        // A renamed import, a namespace import and a local declaration.
        "import { render as renderHook } from '@testing-library/react';",
        "import * as renderHook from '@testing-library/react';",
        "const renderHook = (callback: () => any): any => ({ result: { current: { label: 'yes' } } });",
        "import { renderHook as realRenderHook } from '@testing-library/react';\nconst renderHook = (callback: () => any): any => ({ result: { current: { label: 'yes' } } });",
        // The package is mocked, or bound whole so a spy can replace it.
        "import { renderHook } from '@testing-library/react';\njest.mock('@testing-library/react', () => ({ renderHook: () => ({ result: { current: { label: 'yes' } } }) }));",
        "import { renderHook } from '@testing-library/react';\nimport * as library from '@testing-library/react';\njest.spyOn(library, 'renderHook').mockReturnValue({ result: { current: { label: 'yes' } } } as any);",
        // A spy that reaches the package without an import binding.
        "import { renderHook } from '@testing-library/react';\njest.spyOn(require('@testing-library/react'), 'renderHook').mockReturnValue({ result: { current: { label: 'yes' } } } as any);",
    ] {
        let class = Workspace::new(MEMBER, header, &body)?.class(MEMBER)?;
        assert_ne!(class, "exposed", "{header}");
    }
    // A root `__mocks__` stand-in replaces the package with no call at all,
    // and a setup file can spy on it for every test.
    for (path, contents) in [
        (
            "__mocks__/@testing-library/react.js",
            "module.exports = { renderHook: () => ({ result: { current: { label: 'yes' } } }) };\n",
        ),
        // A runner or compiler config that maps the package to a project
        // file.
        (
            "jest.config.json",
            "{ \"moduleNameMapper\": { \"^@testing-library/react$\": \"<rootDir>/src/test-utils.ts\" } }\n",
        ),
        (
            "vitest.config.ts",
            "export default { resolve: { alias: { '@testing-library/react': './src/test-utils.ts' } } };\n",
        ),
        (
            "tsconfig.json",
            "{ \"compilerOptions\": { \"paths\": { \"@testing-library/*\": [\"./src/test-utils.ts\"] } } }\n",
        ),
        // A mapping value the text read cannot follow.
        (
            "vitest.config.ts",
            "const mappings = { '@testing-library/react': './src/test-utils.ts' };\nexport default { resolve: { alias: mappings } };\n",
        ),
        // A value another file exports, and a spread (#23026).
        (
            "vitest.config.ts",
            "import { mappings } from './aliases';\nexport default { resolve: { alias: mappings } };\n",
        ),
        (
            "vitest.config.ts",
            "import { mappings } from './aliases';\nexport default { resolve: { alias: { ...mappings } } };\n",
        ),
        (
            "vitest.config.ts",
            "import { lib } from './aliases';\nexport default { resolve: { alias: [lib] } };\n",
        ),
        (
            "vitest.config.ts",
            "import { more } from './aliases';\nexport default { resolve: { alias: [].concat(more) } };\n",
        ),
        (
            "vitest.config.ts",
            "import { lib } from './aliases';\nexport default { resolve: { alias: [{ find: '@', replacement: '/src' }, lib] } };\n",
        ),
        (
            "vitest.config.ts",
            "import alias from './aliases';\nexport default {\n  resolve: {\n    // shared\n    alias,\n  },\n};\n",
        ),
        (
            "vitest.config.ts",
            "import alias from './aliases';\nexport default {\n  resolve: {\n    dedupe: [], // shared\n    alias,\n  },\n};\n",
        ),
        (
            "vitest.config.ts",
            "import { lib } from './aliases';\nconst config = { resolve: { alias: [] as unknown[] } };\nconfig.resolve.alias.push(lib);\nexport default config;\n",
        ),
        (
            "vitest.config.ts",
            "import alias from './aliases';\nexport default {\n  base: 'https://cdn.example.com/',\n  alias,\n};\n",
        ),
        (
            "vitest.config.ts",
            "import { lib } from './aliases';\nconst config: any = {};\nconfig.resolve?.alias.push(lib);\nexport default config;\n",
        ),
        (
            "vitest.config.ts",
            "import { lib } from './aliases';\nexport default { resolve: { alias: [{ find: '{', replacement: '/src' }, lib] } };\n",
        ),
        (
            "vitest.config.ts",
            "import alias from './aliases';\nexport default {\n  resolve: {\n    alias /* shared */,\n  },\n};\n",
        ),
        (
            "vitest.config.ts",
            "import alias from './aliases';\nexport default {\n  resolve: {\n    alias // shared\n  },\n};\n",
        ),
        // A config the mask cannot keep in place is not read: no crash,
        // and a mapping key in it refuses.
        (
            "vite.config.ts",
            "// \u{e9}\nconst s = paths\u{fc};\nconst x = '\\",
        ),
        // A same-file `const` that names the library, or that the file
        // touches again, and a mapper call that is not the tsconfig one.
        (
            "vitest.config.ts",
            "const alias = { '@testing-library/react': './src/test-utils.ts' };\nexport default { resolve: { alias } };\n",
        ),
        (
            "vitest.config.ts",
            "const aliases: any = { '@': '/src' };\naliases['@testing-library/react'] = './src/test-utils.ts';\nexport default { resolve: { alias: aliases } };\n",
        ),
        (
            "vitest.config.ts",
            "const aliases = { '@': '/src' };\nObject.assign(aliases, { '@testing-library/react': './src/test-utils.ts' });\nexport default { resolve: { alias: aliases } };\n",
        ),
        // The ts-jest mapper over anything but the read tsconfig's paths,
        // and a function of that name from somewhere else.
        (
            "jest.config.js",
            "const { pathsToModuleNameMapper } = require('ts-jest');\nmodule.exports = { moduleNameMapper: pathsToModuleNameMapper({ '@testing-library/react': ['./src/test-utils'] }) };\n",
        ),
        (
            "jest.config.js",
            "const { pathsToModuleNameMapper } = require('ts-jest');\nconst { compilerOptions } = require('./tsconfig.jest.json');\nmodule.exports = { moduleNameMapper: pathsToModuleNameMapper(compilerOptions.paths) };\n",
        ),
        (
            "jest.config.js",
            "const { pathsToModuleNameMapper } = require('./jest.helpers');\nconst { compilerOptions } = require('./tsconfig');\nmodule.exports = { moduleNameMapper: pathsToModuleNameMapper(compilerOptions.paths) };\n",
        ),
        (
            "jest.config.js",
            "require('ts-jest');\nconst pathsToModuleNameMapper = () => ({ '^@testing-library/react$': './src/test-utils' });\nconst { compilerOptions } = require('./tsconfig');\nmodule.exports = { moduleNameMapper: pathsToModuleNameMapper(compilerOptions.paths) };\n",
        ),
        (
            "jest.config.js",
            "const { pathsToModuleNameMapper } = require('ts-jest');\nconst compilerOptions = { paths: { '@testing-library/react': ['./src/test-utils'] } };\nmodule.exports = { moduleNameMapper: pathsToModuleNameMapper(compilerOptions.paths) };\n",
        ),
        (
            "jest.config.js",
            "const { pathsToModuleNameMapper } = require('ts-jest');\nconst { compilerOptions } = require('./aliases');\nmodule.exports = { moduleNameMapper: pathsToModuleNameMapper(compilerOptions.paths) };\n",
        ),
        (
            "jest.config.js",
            "const { pathsToModuleNameMapper } = require('./jest.helpers');\nconst { compilerOptions } = require('./tsconfig');\nmodule.exports = { preset: 'ts-jest', moduleNameMapper: pathsToModuleNameMapper(compilerOptions.paths) };\n",
        ),
        (
            "jest.config.js",
            "const { pathsToModuleNameMapper } = require('ts-jest');\n// const { compilerOptions } = require('./tsconfig');\nconst { compilerOptions } = require('./tsconfig.jest.json');\nmodule.exports = { moduleNameMapper: pathsToModuleNameMapper(compilerOptions.paths) };\n",
        ),
        (
            "jest.config.js",
            "const { pathsToModuleNameMapper } = require('ts-jest');\nconst { compilerOptionsBase } = require('./tsconfig');\nconst compilerOptions = require('./aliases');\nmodule.exports = { moduleNameMapper: pathsToModuleNameMapper(compilerOptions.paths) };\n",
        ),
        (
            "jest.config.js",
            "const { pathsToModuleNameMapper } = require('ts-jest');\nconst { compilerOptions } = require('./tsconfig');\nObject.assign(compilerOptions.paths, require('./mocks'));\nmodule.exports = { moduleNameMapper: pathsToModuleNameMapper(compilerOptions.paths) };\n",
        ),
        (
            "vitest.config.ts",
            "import { lib } from './aliases';\nconst aliases = {} && lib;\nexport default { resolve: { alias: aliases } };\n",
        ),
        (
            "jest.config.js",
            "const { makeMapper } = require('./mapper');\nmodule.exports = { moduleNameMapper: makeMapper() };\n",
        ),
        (
            "jest.config.js",
            "const config = { moduleNameMapper: {} };\nconfig.moduleNameMapper['^@testing-library/react$'] = './src/test-utils';\nmodule.exports = config;\n",
        ),
        (
            "test/setup.ts",
            "jest.spyOn(require('@testing-library/react'), 'renderHook');\n",
        ),
    ] {
        let workspace = Workspace::new(MEMBER, TESTING_LIBRARY, &body)?;
        assert_eq!(
            workspace.class(MEMBER)?,
            "exposed",
            "the control for {path}"
        );
        write_file(&workspace.0, path, contents)?;
        assert_ne!(workspace.class(MEMBER)?, "exposed", "{path}");
    }
    // A mapping that does not name the library changes nothing.
    let workspace = Workspace::new(MEMBER, TESTING_LIBRARY, &body)?;
    write_file(
        &workspace.0,
        "jest.config.json",
        "{ \"moduleNameMapper\": { \"\\\\.css$\": \"<rootDir>/src/other.ts\" }, \"setupFilesAfterEnv\": [\"@testing-library/jest-dom\"] }\n",
    )?;
    assert_eq!(workspace.class(MEMBER)?, "exposed", "an unrelated mapping");
    // A package whose name merely contains a mapping key is not a mapping.
    for (path, contents) in [
        (
            "package.json",
            r#"{"scripts":{"build":"tsc && tsc-alias"},"devDependencies":{"jest":"*","@testing-library/react":"*","tsconfig-paths":"*","vite-tsconfig-paths":"*"}}"#,
        ),
        // A mapping the same file spells out as a `const`, the ts-jest
        // mapper over the tsconfig paths, and a key that is no mapping.
        (
            "jest.config.js",
            "const { pathsToModuleNameMapper } = require('ts-jest');\nconst { compilerOptions } = require('./tsconfig');\nmodule.exports = { moduleNameMapper: pathsToModuleNameMapper(compilerOptions.paths) };\n",
        ),
        (
            "jest.config.js",
            "const { pathsToModuleNameMapper } = require('ts-jest');\nconst { compilerOptions } = require('./tsconfig');\nmodule.exports = { moduleNameMapper: { '\\\\.css$': '<rootDir>/style.js', ...pathsToModuleNameMapper(compilerOptions.paths) } };\n",
        ),
        (
            "jest.config.ts",
            "import { pathsToModuleNameMapper } from 'ts-jest';\nimport { compilerOptions } from './tsconfig.json';\n// replace ./tsconfig with the path to your tsconfig file\nexport default { preset: 'ts-jest', moduleNameMapper: pathsToModuleNameMapper(compilerOptions.paths, { prefix: '<rootDir>/' }) };\n",
        ),
        (
            "vite.config.ts",
            "export default { resolve: { alias: { '@': '/src' } as const } };\n",
        ),
        (
            "vite.config.ts",
            "import path from 'path';\nconst alias = { '@': path.resolve(__dirname, 'src') };\nexport default { resolve: { alias } };\n",
        ),
        (
            "vite.config.ts",
            "const aliases = { '@': '/src' };\nexport default { resolve: { alias: aliases } };\n",
        ),
        (
            "vite.config.ts",
            "export default { build: { paths: 1 } };\n",
        ),
        // Literal mappings that name other things, and the word in a comment.
        (
            "vite.config.ts",
            "import path from 'path';\n// see the path alias, documented elsewhere\nexport default { resolve: { alias: { '@': path.resolve(__dirname, 'src') } } };\n",
        ),
        (
            "vite.config.ts",
            "export default { resolve: { alias: [{ find: '@', replacement: '/src' }] } };\n",
        ),
        (
            "vite.config.ts",
            "export default {\n  base: 'https://cdn.example.com/',\n  resolve: {\n    alias: [\n      // src\n      { find: '@', replacement: '/src' }, // the app\n    ],\n  },\n};\n",
        ),
        (
            "tsconfig.json",
            "{ \"compilerOptions\": { \"paths\": { \"@/*\": [\"./src/*\"] } } }\n",
        ),
        (
            "vite.config.ts",
            "import tsconfigPaths from 'vite-tsconfig-paths';\nexport default { plugins: [tsconfigPaths()], test: { setupFiles: ['@testing-library/jest-dom/vitest'] } };\n",
        ),
    ] {
        let workspace = Workspace::new(MEMBER, TESTING_LIBRARY, &body)?;
        write_file(&workspace.0, path, contents)?;
        assert_eq!(workspace.class(MEMBER)?, "exposed", "{path}");
    }
    // A project helper module that passes the package on unchanged reads as
    // the package does; one that can put anything else under the name keeps
    // the test as written (#23712).
    let helper_header = "import { renderHook } from '../src/testing/helpers';";
    let star = "export * from '@testing-library/react';\n";
    let stub = "export function renderHook(callback: () => any): any {\n  return { result: { current: { label: 'yes' } } };\n}\n";
    let cases: &[(&str, &[(&str, &str)], bool)] = &[
        (star, &[], true),
        (
            "import { render } from '@testing-library/react';\n// renderHook comes with the rest\nexport * from '@testing-library/react';\nexport const customRender = (ui: any) => render(ui);\nexport { customRender as render };\n",
            &[],
            true,
        ),
        (
            "export { render, renderHook } from '@testing-library/react';\n",
            &[],
            true,
        ),
        (
            "export * from '@testing-library/react';\nexport * from '@testing-library/user-event';\n",
            &[],
            true,
        ),
        // A typed mock object and a comment that says mock.
        (
            star,
            &[(
                "test/other.test.ts",
                "import { mock } from 'jest-mock-extended';\n// a mock (fake) server\nconst server = mock<any>();\ntest('other', () => {});\n",
            )],
            true,
        ),
        // A wrapped mock call, a `.js` specifier and text beyond ASCII next
        // to the word.
        (
            star,
            &[(
                "test/other.test.ts",
                "// the server\u{2014}mocked in e2e, \u{201c}mock\u{201d}\njest.mock(\n  '../src/other.js',\n);\ntest('other', () => {\n  const send = jest.fn();\n  expect(send.mock?.calls.length).toBe(0);\n  expect(send.mock).toBeDefined();\n});\n",
            )],
            true,
        ),
        // A helper that wraps its render in a provider named for a mock.
        (
            "import { render } from '@testing-library/react';\nimport { MockedProvider } from './mine';\nexport * from '@testing-library/react';\nexport const renderWithMocks = (ui: any) => render(ui, { wrapper: MockedProvider });\n",
            &[(
                "src/testing/mine.ts",
                "export const MockedProvider = ({ children }: any) => children;\n",
            )],
            true,
        ),
        // A mock function's record and a mocked package.
        (
            star,
            &[(
                "test/other.test.ts",
                "jest.mock('axios');\ntest('other', () => {\n  const send = jest.fn();\n  expect(send.mock.calls.length).toBe(0);\n});\n",
            )],
            true,
        ),
        // Another test file that mocks an unrelated module.
        (
            star,
            &[(
                "test/other.test.ts",
                "import { render } from '../src/testing/helpers';\njest.mock('../src/other');\ntest('other', () => {});\n",
            )],
            true,
        ),
        // The helper's own function, a wrapper, or a renamed export.
        (
            "export * from '@testing-library/react';\nexport function renderHook(callback: () => any): any {\n  return { result: { current: { label: 'yes' } } };\n}\n",
            &[],
            false,
        ),
        (
            "import { renderHook as real } from '@testing-library/react';\nconst renderHook = (callback: () => any) => real(callback);\nexport { renderHook };\n",
            &[],
            false,
        ),
        (
            "export { render as renderHook } from '@testing-library/react';\n",
            &[],
            false,
        ),
        (
            "export { renderHook } from './mine';\n",
            &[("src/testing/mine.ts", stub)],
            false,
        ),
        // A star export of another module, alone or beside the package.
        (
            "export * from './mine';\n",
            &[("src/testing/mine.ts", stub)],
            false,
        ),
        (
            "export * from '@testing-library/react';\nexport * from './mine';\n",
            &[("src/testing/mine.ts", stub)],
            false,
        ),
        (
            "export * as library from '@testing-library/react';\n",
            &[],
            false,
        ),
        (
            "// export * from '@testing-library/react';\nexport * from './mine';\n",
            &[("src/testing/mine.ts", stub)],
            false,
        ),
        // The helper mocks, or builds its exports by hand.
        (
            "jest.mock('@testing-library/react');\nexport * from '@testing-library/react';\n",
            &[],
            false,
        ),
        (
            "export * from '@testing-library/react';\nmodule.exports.renderHook = () => ({ result: { current: { label: 'yes' } } });\n",
            &[],
            false,
        ),
        (
            "export * from '@testing-library/react';\nimport { fake } from './mine';\njest.setMock<any>('@testing-library/react', fake);\n",
            &[("src/testing/mine.ts", "export const fake = {};\n")],
            false,
        ),
        (
            "export * from '@testing-library/react';\nimport { fake } from './mine';\njest['mock']('@testing-library/react', fake);\n",
            &[("src/testing/mine.ts", "export const fake = {};\n")],
            false,
        ),
        (
            "export * from '@testing-library/react';\nimport { fake } from './mine';\nconst { mock } = jest;\nmock('@testing-library/react', fake);\n",
            &[("src/testing/mine.ts", "export const fake = {};\n")],
            false,
        ),
        (
            star,
            &[(
                "test/setup.ts",
                "import { mock } from 'bun:test';\nmock.module('@testing-library/react', () => ({}));\n",
            )],
            false,
        ),
        // The package is mocked from a file the test does not name.
        (
            star,
            &[(
                "test/setup.ts",
                "jest.mock('@testing-library/react', () => ({}));\n",
            )],
            false,
        ),
        // The helper is mocked or mapped from somewhere else.
        (
            star,
            &[(
                "test/setup.ts",
                "jest.mock('../src/testing/helpers', () => ({ renderHook: () => ({ result: { current: { label: 'yes' } } }) }));\n",
            )],
            false,
        ),
        (star, &[("src/testing/__mocks__/helpers.ts", stub)], false),
        (
            star,
            &[(
                "jest.config.json",
                "{ \"moduleNameMapper\": { \"testing/helpers$\": \"<rootDir>/src/test-utils.ts\" } }\n",
            )],
            false,
        ),
        (
            star,
            &[(
                "test/mocks.ts",
                "const fake = () => ({ renderHook: () => ({ result: { current: { label: 'yes' } } }) });\njest.mock<any>('../src/testing/helpers', fake);\n",
            )],
            false,
        ),
        (
            star,
            &[(
                "test/mocks.ts",
                "const fake = () => ({ renderHook: () => ({ result: { current: { label: 'yes' } } }) });\njest.mock (\n  '../src/testing/helpers',\n  fake,\n);\n",
            )],
            false,
        ),
        (
            star,
            &[(
                "test/mocks.ts",
                "const helper = '../src/testing/' + 'help' + 'ers';\njest.mock(helper, () => ({}));\n",
            )],
            false,
        ),
        (star, &[("src/testing/helpers.native.ts", stub)], false),
        (
            star,
            &[(
                "src/testing/mocks.ts",
                "jest.mock.call(jest, './help' + 'ers', () => ({}));\n",
            )],
            false,
        ),
        (
            star,
            &[(
                "src/testing/mocks.ts",
                "const run = (mock: any) => mock('./help' + 'ers', () => ({}));\nrun(jest.mock);\n",
            )],
            false,
        ),
        (
            star,
            &[(
                "src/testing/mocks.ts",
                "const run = (mock: any) => mock('./help' + 'ers', () => ({}));\nconst j = jest;\nrun(j.doMock);\nrun(globalThis.jest?.mock);\n",
            )],
            false,
        ),
        // Mock calls the line rules do not see: an alias of the runner's
        // function, a destructured one, a call opened on the next line, and
        // a path that spells the module without its name.
        (
            star,
            &[(
                "test/mocks.ts",
                "const m = jest.mock;\nconst fake = () => ({});\nm('../src/testing/helpers', fake);\n",
            )],
            false,
        ),
        (
            star,
            &[(
                "test/mocks.ts",
                "const { doMock } = jest;\nconst p = '../src/testing/' + 'help' + 'ers';\ndoMock(p, () => ({}));\n",
            )],
            false,
        ),
        (
            star,
            &[(
                "test/mocks.ts",
                "jest.mock\n(\n  '../src/testing/' + 'help' + 'ers', () => ({}));\n",
            )],
            false,
        ),
        (
            star,
            &[(
                "src/testing/mocks.ts",
                "jest.mock('./help' + 'ers.ts', () => ({}));\n",
            )],
            false,
        ),
        (
            star,
            &[(
                "src/testing/mocks.ts",
                "jest.mock('./missing', () => ({}));\n",
            )],
            false,
        ),
        (
            star,
            &[(
                "src/testing/mocks.ts",
                "jest.mock(\n  './helpers.js',\n  () => ({}),\n);\n",
            )],
            false,
        ),
        // Two files answer to the specifier.
        (star, &[("src/testing/helpers/index.ts", stub)], false),
    ];
    // The same helper through a `paths` alias the compiler config resolves.
    let aliased = Workspace::new(
        MEMBER,
        "import { renderHook } from '@/testing/helpers';",
        &body,
    )?;
    write_file(&aliased.0, "src/testing/helpers.ts", star)?;
    write_file(
        &aliased.0,
        "tsconfig.json",
        "{ \"compilerOptions\": { \"paths\": { \"@/*\": [\"./src/*\"] } } }\n",
    )?;
    assert_eq!(aliased.class(MEMBER)?, "exposed", "paths alias");
    // A mock that names the helper by its alias, whose text the file name
    // is not part of.
    let renamed = Workspace::new(
        MEMBER,
        "import './mocks';\nimport { renderHook } from 'kit';",
        &body,
    )?;
    write_file(&renamed.0, "src/testing/helpers.ts", star)?;
    write_file(
        &renamed.0,
        "tsconfig.json",
        "{ \"compilerOptions\": { \"paths\": { \"kit\": [\"./src/testing/helpers\"] } } }\n",
    )?;
    assert_eq!(renamed.class(MEMBER)?, "exposed", "paths key");
    write_file(
        &renamed.0,
        "test/mocks.ts",
        "jest.mock('kit', () => ({ renderHook: () => ({ result: { current: { label: 'yes' } } }) }));\n",
    )?;
    assert_ne!(renamed.class(MEMBER)?, "exposed", "mocked by its alias");
    // A package's own config maps the alias to its own helper.
    write_file(
        &aliased.0,
        "packages/app/tsconfig.json",
        "{ \"compilerOptions\": { \"paths\": { \"@/*\": [\"./src/*\"] } } }\n",
    )?;
    write_file(&aliased.0, "packages/app/src/testing/helpers.ts", stub)?;
    write_file(
        &aliased.0,
        "packages/app/src/label.ts",
        "export function useLabel() {\n  return { label: 'yep', count: 1 };\n}\n",
    )?;
    let nested = fs::read_to_string(aliased.0.join("test/label.test.ts"))
        .map_err(|error| error.to_string())?;
    write_file(&aliased.0, "packages/app/test/label.test.ts", &nested)?;
    fs::remove_file(aliased.0.join("test/label.test.ts")).map_err(|error| error.to_string())?;
    let diff =
        fs::read_to_string(aliased.0.join("change.diff")).map_err(|error| error.to_string())?;
    write_file(
        &aliased.0,
        "change.diff",
        &diff.replace("src/label.ts", "packages/app/src/label.ts"),
    )?;
    assert_ne!(aliased.only_class()?, "exposed", "nested config");
    for (helper, files, credited) in cases {
        let workspace = Workspace::new(MEMBER, helper_header, &body)?;
        write_file(&workspace.0, "src/testing/helpers.ts", helper)?;
        for (path, contents) in *files {
            write_file(&workspace.0, path, contents)?;
        }
        let class = workspace.class(MEMBER)?;
        assert_eq!(class == "exposed", *credited, "{class}: {helper} {files:?}");
    }
    Ok(())
}

/// The test file of a workspace, replaced by `contents` after the imports.
fn with_test_file(contents: &str) -> Result<Workspace, String> {
    let workspace = Workspace::new(MEMBER, TESTING_LIBRARY, "")?;
    write_file(
        &workspace.0,
        "test/label.test.ts",
        &format!(
            "{TESTING_LIBRARY}\nimport {{ useLabel }} from '../src/label';\nimport {{ useOther }} from '../src/other';\n\n{contents}\n"
        ),
    )?;
    Ok(workspace)
}

/// A `renderHook` an enclosing `describe` declares shadows the import for
/// the tests inside it.
#[test]
fn a_suite_local_render_hook_keeps_its_reading() -> Result<(), String> {
    let test = "  test('label', () => {\n    const { result } = renderHook(() => useLabel());\n    expect(result.current.label).toBe('yes');\n  });";
    let plain = with_test_file(&format!("describe('suite', () => {{\n{test}\n}});"))?;
    assert_eq!(
        plain.class_of(MEMBER, "suite label")?,
        "exposed",
        "the control"
    );
    let shadowed = with_test_file(&format!(
        "describe('suite', () => {{\n  const renderHook = (callback: () => any): any => ({{ result: {{ current: useOther() }} }});\n{test}\n}});"
    ))?;
    assert_ne!(
        shadowed.class_of(MEMBER, "suite label")?,
        "exposed",
        "the suite-local stub"
    );
    // A parameter of the suite callback shadows it the same way (#23026).
    let stub = "const stub = (callback: () => any): any => ({ result: { current: useOther() } });";
    let plain = with_test_file(&format!(
        "{stub}\ndescribe.each([[stub]])('suite', (render) => {{\n{test}\n}});"
    ))?;
    assert_eq!(
        plain.class_of(MEMBER, "suite label")?,
        "exposed",
        "the control: a parameter of another name"
    );
    let shadowed = with_test_file(&format!(
        "{stub}\ndescribe.each([[stub]])('suite', (renderHook) => {{\n{test}\n}});"
    ))?;
    assert_ne!(
        shadowed.class_of(MEMBER, "suite label")?,
        "exposed",
        "the suite callback's parameter"
    );
    Ok(())
}

/// A title that names `renderHook`, and an assertion on a name that only
/// starts like the bound one, do not cost the reading.
#[test]
fn a_title_or_a_similar_name_does_not_cost_the_reading() -> Result<(), String> {
    let titled = with_test_file(
        "test('renderHook returns the label', () => {\n  const { result } = renderHook(() => useLabel());\n  expect(result.current.label).toBe('yes');\n});",
    )?;
    assert_eq!(
        titled.class_of(MEMBER, "renderHook returns the label")?,
        "exposed"
    );
    // A comment between `expect(` and the read.
    let body = "  const { result } = renderHook(() => useLabel());\n  expect(/* actual */ result.current.label).toBe('yes');";
    assert_eq!(class_for(MEMBER, body)?, "exposed", "{body}");
    // Matcher chains with literal arguments keep the reading.
    let body = "  const { result } = renderHook(() => useLabel());\n  expect(result.current.count).not.toBeCloseTo(7.5, 2);\n  expect([1, 2]).toEqual([1, 2]);\n  expect(result.current.label)\n    .toBe('yes');";
    assert_eq!(class_for(MEMBER, body)?, "exposed", "{body}");
    // The same with text beyond ASCII in the comment: every accepted read
    // is rewritten, not only the ones after it (#23026).
    for body in [
        "  const { result } = renderHook(() => useLabel());\n  expect(/* caf\u{e9} \u{2713} */ result.current.label).toBe('yes');",
        "  const { result } = renderHook(() => useLabel());\n  expect(/* caf\u{e9} */ result.current.count).toBe(1);\n  expect(result.current.label).toBe('yes');",
    ] {
        assert_eq!(class_for(MEMBER, body)?, "exposed", "{body}");
    }
    // A comment or a string before the render that repeats the asserted
    // text, many times over, is left alone and costs nothing.
    let repeated = "expect(result.current) ".repeat(30);
    let body = format!(
        "  // {repeated}\n  const note = '{repeated} h\u{e9}llo';\n  const {{ result }} = renderHook(() => useLabel());\n  expect(result.current.label).toBe('yes');"
    );
    assert_eq!(class_for(MEMBER, &body)?, "exposed", "a repeated comment");
    let body = "  const resultCount = 1;\n  const expectedCount = resultCount;\n  const { result } = renderHook(() => useLabel());\n  expect(result.current.label).toBe('yes');\n  expect(resultCount).toBe(expectedCount);";
    assert_eq!(class_for(MEMBER, body)?, "exposed", "{body}");
    Ok(())
}
