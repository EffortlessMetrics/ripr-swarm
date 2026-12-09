//! RIPR-SPEC-0243 / #17392: a local bound once to the owner's own call holds
//! the owner's return value, so it is not a side channel for a changed effect.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER_OLD: &str = "export const log: string[] = [];\n\nexport function day(v: number): number {\n  log.push(\"a\");\n  return v + 1;\n}\n";
const OWNER_NEW: &str = "export const log: string[] = [];\n\nexport function day(v: number): number {\n  log.push(\"b\");\n  return v + 1;\n}\n";
const DIFF: &str = "diff --git a/src/day.ts b/src/day.ts\n--- a/src/day.ts\n+++ b/src/day.ts\n@@ -1,6 +1,6 @@\n export const log: string[] = [];\n \n export function day(v: number): number {\n-  log.push(\"a\");\n+  log.push(\"b\");\n   return v + 1;\n }\n";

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
    fn new(body: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
        let root = parent.join(format!(
            "ripr-ts-effect-owner-alias-{}-{}",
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
        assert_ne!(OWNER_OLD, OWNER_NEW, "the seeded change must differ");
        write_file(root, "src/day.ts", OWNER_NEW)?;
        write_file(
            root,
            "test/day.test.ts",
            &format!(
                "import {{ expect, it }} from 'vitest';\nimport {{ day, log }} from '../src/day';\nit('day', async () => {{\n{body}\n}});\n"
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
        // Fixture construction: the changed statement is the side effect on
        // line 4 and the one test relates to the owner by a direct call.
        assert_eq!(finding["probe"]["family"], "side_effect", "{finding}");
        assert_eq!(finding["probe"]["file"], "src/day.ts", "{finding}");
        assert_eq!(finding["probe"]["line"], 4, "{finding}");
        assert_eq!(
            finding["related_tests"][0]["relation_reason"], "direct_owner_call",
            "{finding}"
        );
        assert_eq!(
            finding["related_tests"][0]["oracle_strength"], "strong",
            "extraction still sees an exact assertion: {finding}"
        );
        Ok(finding)
    }
}

fn class_for(body: &str) -> Result<String, String> {
    let workspace = Workspace::new(body)?;
    let finding = workspace.finding()?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing class: {finding}"))
}

#[test]
fn a_local_bound_to_the_owner_call_does_not_observe_its_side_effect() -> Result<(), String> {
    for body in [
        "  const result = day(0);\n  expect(result).toBe(1);",
        "  const result = await day(0);\n  expect(result).toBe(1);",
    ] {
        assert_eq!(class_for(body)?, "weakly_exposed", "{body}");
    }
    Ok(())
}

#[test]
fn the_inline_owner_call_and_the_aliased_local_read_the_same() -> Result<(), String> {
    let inline = class_for("  expect(day(0)).toBe(1);")?;
    let aliased = class_for("  const result = day(0);\n  expect(result).toBe(1);")?;
    assert_eq!(inline, aliased);
    Ok(())
}

#[test]
fn a_side_channel_local_still_observes_the_changed_effect() -> Result<(), String> {
    // Control: the changed effect is read through the module log, and a local
    // that is not initialized from the owner call keeps the side-channel
    // reading.
    assert_eq!(
        class_for("  day(0);\n  const seen = log;\n  expect(seen).toEqual(['b']);")?,
        "exposed"
    );
    Ok(())
}
