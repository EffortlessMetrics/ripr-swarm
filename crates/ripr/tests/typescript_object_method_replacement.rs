//! RIPR-SPEC-0243 / #17990: a test that replaces the changed method of an
//! exported object literal runs the replacement, so the call earns no credit.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "export const api = {\n  rate(region: string): number {\n    return 21;\n  },\n  fee: (n: number): number => {\n    return n + 1;\n  },\n};\n";
const DIFF: &str = "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,5 +1,5 @@\n export const api = {\n   rate(region: string): number {\n-    return 20;\n+    return 21;\n   },\n   fee: (n: number): number => {\n";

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
    fn new(tests: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
        let root = parent.join(format!(
            "ripr-ts-object-method-replacement-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
        let workspace = Self(root);
        let root = &workspace.0;
        write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
        write_file(
            root,
            "package.json",
            r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
        )?;
        write_file(root, "src/m.ts", OWNER)?;
        write_file(
            root,
            "test/m.test.ts",
            &format!(
                "import {{ expect, it, vi }} from 'vitest';\nimport {{ api }} from '../src/m';\nconst other = {{ rate: () => 1 }};\n{tests}\n"
            ),
        )?;
        write_file(root, "change.diff", DIFF)?;
        Ok(workspace)
    }

    fn finding(&self) -> Result<Value, String> {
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
        let finding = findings.first().ok_or("missing finding")?.clone();
        // Fixture construction: the changed line is the `rate` method's
        // return inside the object literal `api`. Its owner is the method where
        // the test uses `api` for nothing else, and `api` otherwise (#21708).
        assert_eq!(finding["probe"]["file"], "src/m.ts", "{finding}");
        assert_eq!(finding["probe"]["line"], 3, "{finding}");
        assert!(
            ["typescript:src/m.ts::api", "typescript:src/m.ts::rate"]
                .iter()
                .any(|owner| finding["probe"]["owner"] == *owner),
            "{finding}"
        );
        Ok(finding)
    }
}

/// The finding's class and whether it names the fabricated-spy limitation.
fn read(tests: &str) -> Result<(String, bool), String> {
    let finding = Workspace::new(tests)?.finding()?;
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("missing class: {finding}"))?
        .to_string();
    let named = finding["evidence"].as_array().is_some_and(|evidence| {
        evidence.iter().any(|line| {
            line.as_str() == Some("typescript_limitation: typescript_spy_fabricated_observer")
        })
    });
    Ok((class, named))
}

fn one_test(body: &str) -> String {
    format!("it('t', () => {{\n{body}\n}});")
}

#[test]
fn a_replaced_object_literal_method_is_not_credited() -> Result<(), String> {
    for body in [
        "  vi.spyOn(api, 'rate').mockReturnValue(20);\n  expect(api.rate('eu')).toBe(20);",
        "  vi.spyOn(api, \"rate\").mockImplementation(() => 20);\n  expect(api.rate('eu')).toBe(20);",
        "  const spy = vi.spyOn(api, 'rate');\n  spy.mockReturnValue(20);\n  expect(api.rate('eu')).toBe(20);",
        "  api.rate = () => 20;\n  expect(api.rate('eu')).toBe(20);",
        "  api.rate = vi.fn(() => 20);\n  expect(api.rate('eu')).toBe(20);",
        "  jest.spyOn(api, 'rate').mockImplementation(() => 20);\n  expect(api.rate('eu')).toBe(20);",
        // Inspecting the double captures nothing.
        "  vi.spyOn(api, 'rate').mockReturnValue(20);\n  expect(api.rate('eu')).toBe(20);\n  expect(api.rate).toHaveBeenCalledTimes(1);",
    ] {
        let (class, named) = read(&one_test(body))?;
        assert_eq!(class, "no_static_path", "{body}");
        assert!(named, "the finding must name the replacement: {body}");
    }
    Ok(())
}

#[test]
fn calls_that_run_the_changed_method_stay_exposed() -> Result<(), String> {
    for body in [
        // Control: the plain call.
        "  expect(api.rate('eu')).toBe(20);",
        // A spy that only calls through runs the changed body.
        "  const spy = vi.spyOn(api, 'rate');\n  expect(api.rate('eu')).toBe(20);\n  expect(spy).toHaveBeenCalledTimes(1);",
        // Another member is replaced.
        "  vi.spyOn(api, 'fee').mockReturnValue(1);\n  expect(api.rate('eu')).toBe(20);",
        "  api.fee = () => 1;\n  expect(api.rate('eu')).toBe(20);",
        // The same member name on another object.
        "  vi.spyOn(other, 'rate').mockReturnValue(20);\n  expect(api.rate('eu')).toBe(20);",
        // A fabricated spy on a global.
        "  vi.spyOn(console, 'log').mockImplementation(() => {});\n  expect(api.rate('eu')).toBe(20);",
        // The spy is restored before the asserted call.
        "  const spy = vi.spyOn(api, 'rate').mockReturnValue(1);\n  spy.mockRestore();\n  expect(api.rate('eu')).toBe(20);",
        "  vi.spyOn(api, 'rate').mockReturnValue(1);\n  vi.restoreAllMocks();\n  expect(api.rate('eu')).toBe(20);",
        // The replacement delegates to the captured real method.
        "  const real = api.rate;\n  vi.spyOn(api, 'rate').mockImplementation((r) => real(r));\n  expect(api.rate('eu')).toBe(20);",
        "  const real = api.rate.bind(api);\n  api.rate = (r) => real(r);\n  expect(api.rate('eu')).toBe(20);",
        // The asserted call runs before the replacement.
        "  expect(api.rate('eu')).toBe(20);\n  vi.spyOn(api, 'rate').mockReturnValue(1);",
        // A one-shot value is spent before the asserted call.
        "  vi.spyOn(api, 'rate').mockReturnValueOnce(1);\n  api.rate('us');\n  expect(api.rate('eu')).toBe(20);",
        // The member is compared, not assigned.
        "  expect(api.rate === undefined).toBe(false);\n  expect(api.rate('eu')).toBe(20);",
    ] {
        let (class, named) = read(&one_test(body))?;
        assert_eq!(class, "exposed", "{body}");
        assert!(!named, "nothing was replaced: {body}");
    }
    Ok(())
}

#[test]
fn a_sibling_test_that_runs_the_method_keeps_the_credit() -> Result<(), String> {
    let tests = format!(
        "{}\nit('real', () => {{\n  expect(api.rate('eu')).toBe(20);\n}});",
        one_test(
            "  vi.spyOn(api, 'rate').mockReturnValue(20);\n  expect(api.rate('eu')).toBe(20);"
        )
    );
    let (class, named) = read(&tests)?;
    assert_eq!(class, "exposed");
    assert!(named, "the replacing test is still named");
    Ok(())
}
