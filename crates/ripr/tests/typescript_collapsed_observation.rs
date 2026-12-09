//! RIPR-SPEC-0243 rule 24 / #17980: an asserted projection of the owner call
//! (`.length`, `[n]`, `.at(n)`, `.includes(x)`, a comparison) that is the same
//! for the old and the new returned literal does not witness the change.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A function owner whose only statement returns `literal`.
fn owner(literal: &str) -> String {
    format!("export function f(name: string): any {{\n  return {literal};\n}}\n")
}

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

/// A whole-file unified diff for a change that keeps the line count.
fn whole_file_diff(old: &str, new: &str) -> Result<String, String> {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    if old_lines.len() != new_lines.len() || old == new {
        return Err("the seeded change must replace lines in place".to_string());
    }
    let count = old_lines.len();
    let mut diff = format!(
        "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,{count} +1,{count} @@\n"
    );
    for (old_line, new_line) in old_lines.iter().zip(&new_lines) {
        if old_line == new_line {
            diff.push_str(&format!(" {old_line}\n"));
        } else {
            diff.push_str(&format!("-{old_line}\n+{new_line}\n"));
        }
    }
    Ok(diff)
}

impl Workspace {
    fn new(old: &str, new: &str, body: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
        let root = parent.join(format!(
            "ripr-ts-collapsed-observation-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
        let workspace = Self(root);
        let root = &workspace.0;
        let owner_old = owner(old);
        let owner_new = owner(new);
        write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
        write_file(
            root,
            "package.json",
            r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
        )?;
        write_file(root, "src/m.ts", &owner_new)?;
        write_file(
            root,
            "test/m.test.ts",
            &format!(
                "import {{ expect, it }} from 'vitest';\nimport {{ f }} from '../src/m';\nit('t', () => {{\n{body}\n}});\n"
            ),
        )?;
        write_file(
            root,
            "change.diff",
            &whole_file_diff(&owner_old, &owner_new)?,
        )?;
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
        assert_eq!(findings.len(), 1, "one changed line: {report}");
        let finding = findings.first().ok_or("missing finding")?.clone();
        // Fixture construction: the probe is the changed `return` line of
        // the owner, and the one test relates to it with an exact assertion.
        assert_eq!(finding["probe"]["file"], "src/m.ts", "{finding}");
        let expression = finding["probe"]["expression"].as_str().unwrap_or_default();
        assert!(
            expression.trim_start().starts_with("return "),
            "the probe is the changed return: {finding}"
        );
        assert_eq!(
            finding["related_tests"][0]["oracle_strength"], "strong",
            "extraction still sees an exact assertion: {finding}"
        );
        Ok(finding)
    }
}

fn class_for(old: &str, new: &str, body: &str) -> Result<String, String> {
    let workspace = Workspace::new(old, new, body)?;
    let finding = workspace.finding()?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing class: {finding}"))
}

const ARRAY_OLD: &str = "[\"a\", \"b\"]";
const ARRAY_NEW: &str = "[\"a\", \"c\"]";

#[test]
fn a_projection_equal_for_both_literals_does_not_witness_the_change() -> Result<(), String> {
    for (old, new, body) in [
        (
            "\"user\"",
            "\"mate\"",
            "  expect(f(\"bo\").length).toBe(4);",
        ),
        (ARRAY_OLD, ARRAY_NEW, "  expect(f(\"x\").length).toBe(2);"),
        (ARRAY_OLD, ARRAY_NEW, "  expect(f(\"x\")[0]).toBe(\"a\");"),
        (
            ARRAY_OLD,
            ARRAY_NEW,
            "  expect(f(\"x\").at(0)).toBe(\"a\");",
        ),
        (
            ARRAY_OLD,
            ARRAY_NEW,
            "  expect(f(\"x\").includes(\"a\")).toBe(true);",
        ),
        (
            ARRAY_OLD,
            ARRAY_NEW,
            "  expect(f(\"x\").includes(\"z\")).toBe(false);",
        ),
        ("\"user\"", "\"used\"", "  expect(f(\"x\")[0]).toBe(\"u\");"),
        ("10", "12", "  expect(f(\"x\") > 5).toBe(true);"),
    ] {
        assert_ne!(
            class_for(old, new, body)?,
            "exposed",
            "{old} -> {new}: {body}"
        );
    }
    assert_eq!(
        class_for(ARRAY_OLD, ARRAY_NEW, "  expect(f(\"x\")[0]).toBe(\"a\");")?,
        "weakly_exposed"
    );
    Ok(())
}

#[test]
fn a_projection_that_differs_between_the_literals_keeps_its_credit() -> Result<(), String> {
    for (old, new, body) in [
        (
            "\"user\"",
            "\"member\"",
            "  expect(f(\"bo\").length).toBe(4);",
        ),
        (
            ARRAY_OLD,
            "[\"a\", \"b\", \"c\"]",
            "  expect(f(\"x\").length).toBe(2);",
        ),
        (ARRAY_OLD, ARRAY_NEW, "  expect(f(\"x\")[1]).toBe(\"b\");"),
        (
            ARRAY_OLD,
            ARRAY_NEW,
            "  expect(f(\"x\").at(-1)).toBe(\"b\");",
        ),
        ("[1, 2]", "[\"1\", 2]", "  expect(f(\"x\")[0]).toBe(1);"),
        (
            ARRAY_OLD,
            ARRAY_NEW,
            "  expect(f(\"x\").includes(\"b\")).toBe(true);",
        ),
        ("\"user\"", "\"used\"", "  expect(f(\"x\")[3]).toBe(\"r\");"),
        ("10", "3", "  expect(f(\"x\") > 5).toBe(true);"),
        ("10", "9.5", "  expect(f(\"x\") >= 10).toBe(true);"),
    ] {
        assert_eq!(
            class_for(old, new, body)?,
            "exposed",
            "{old} -> {new}: {body}"
        );
    }
    Ok(())
}

/// #18256: whitespace on either side of a numeric comparison has no
/// effect on what the test observes. The middle bound splits both values.
#[test]
fn comparison_spacing_preserves_the_observed_boolean() -> Result<(), String> {
    for (operator, same, differs) in [(">", 5, 11), (">=", 10, 12), ("<", 15, 12), ("<=", 12, 10)] {
        for (left, right) in [("", ""), (" ", ""), ("", " "), (" ", " ")] {
            for (bound, exposed) in [(same, false), (differs, true)] {
                let body = format!(r#"  expect(f("x"){left}{operator}{right}{bound}).toBe(true);"#);
                assert_eq!(
                    class_for("10", "12", &body)? == "exposed",
                    exposed,
                    "{body}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn whole_value_and_uncomputed_projections_keep_their_credit() -> Result<(), String> {
    for (old, new, body) in [
        (
            "\"user\"",
            "\"mate\"",
            "  expect(f(\"bo\")).toBe(\"user\");",
        ),
        (
            ARRAY_OLD,
            ARRAY_NEW,
            "  expect(f(\"x\")).toEqual([\"a\", \"b\"]);",
        ),
        (
            "\"user\"",
            "\"mate\"",
            "  expect(f(\"bo\").toUpperCase()).toBe(\"USER\");",
        ),
        (
            "\"user\"",
            "\"mate\"",
            "  expect(f(\"bo\").length).toBe(4);\n  expect(f(\"bo\")).toBe(\"user\");",
        ),
        (
            "\"user\"",
            "\"member\"",
            "  expect(String(f(\"bo\")).length).toBe(4);",
        ),
    ] {
        assert_eq!(
            class_for(old, new, body)?,
            "exposed",
            "{old} -> {new}: {body}"
        );
    }
    Ok(())
}
