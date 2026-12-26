//! #13766: Sinon `spy.args.length` and Jasmine `spy.calls.count()` count
//! calls, so they do not observe a changed argument of the counted call.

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

impl Workspace {
    fn new(assertion: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
        let root = parent.join(format!(
            "ripr-ts-spy-count-{}-{}",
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
        write_file(
            root,
            "src/n.ts",
            "export function notify(log: (m: string) => void): void {\n  log(\"b\");\n}\n",
        )?;
        write_file(
            root,
            "test/n.test.ts",
            &format!(
                "import {{ test, expect }} from 'vitest';\nimport sinon from 'sinon';\nimport {{ notify }} from '../src/n';\ntest('n', () => {{\n  const spy = sinon.spy();\n  notify(spy);\n  {assertion}\n}});\n"
            ),
        )?;
        write_file(
            root,
            "change.diff",
            "diff --git a/src/n.ts b/src/n.ts\n--- a/src/n.ts\n+++ b/src/n.ts\n@@ -1,3 +1,3 @@\n export function notify(log: (m: string) => void): void {\n-  log(\"a\");\n+  log(\"b\");\n }\n",
        )?;
        Ok(workspace)
    }

    fn classification(&self) -> Result<String, String> {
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
                "ripr check exited {}:\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let report: Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
        let findings = report["findings"].as_array().ok_or("missing findings")?;
        assert_eq!(findings.len(), 1, "one changed owner: {report}");
        assert_eq!(findings[0]["related_tests_total"], 1, "{report}");
        findings[0]["classification"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("missing classification: {report}"))
    }
}

#[test]
fn spy_call_count_forms_do_not_observe_a_changed_argument() -> Result<(), String> {
    for assertion in [
        "expect(spy.args.length).toBe(1);",
        "expect(spy.calls.count()).toBe(1);",
        "expect(spy.callCount).toBe(1);",
    ] {
        let class = Workspace::new(assertion)?.classification()?;
        assert_eq!(class, "weakly_exposed", "{assertion}");
    }
    Ok(())
}

#[test]
fn an_assertion_on_the_recorded_argument_keeps_credit() -> Result<(), String> {
    for assertion in [
        "expect(spy.args[0][0]).toBe('b');",
        "expect(spy.firstCall.args[0]).toBe('b');",
    ] {
        let class = Workspace::new(assertion)?.classification()?;
        assert_ne!(class, "weakly_exposed", "{assertion}");
    }
    Ok(())
}
