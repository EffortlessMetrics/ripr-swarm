//! RIPR-SPEC-0243 rule 24 / #17980: an asserted projection of the owner call
//! (`.length`, `[n]`, `.at(n)`, `.includes(x)`) that is the same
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
        Self::with_owners(&owner(old), &owner(new), body)
    }

    /// A workspace whose owner file changes from `owner_old` to `owner_new`.
    fn with_owners(owner_old: &str, owner_new: &str, body: &str) -> Result<Self, String> {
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
        write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
        write_file(
            root,
            "package.json",
            r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
        )?;
        write_file(root, "src/m.ts", owner_new)?;
        write_file(
            root,
            "test/m.test.ts",
            &format!(
                "import {{ expect, it }} from 'vitest';\nimport {{ f }} from '../src/m';\nit('t', () => {{\n{body}\n}});\n"
            ),
        )?;
        write_file(root, "change.diff", &whole_file_diff(owner_old, owner_new)?)?;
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
        let returns: Vec<&Value> = findings
            .iter()
            .filter(|finding| {
                finding["probe"]["expression"]
                    .as_str()
                    .is_some_and(|expression| expression.trim_start().starts_with("return "))
            })
            .collect();
        assert_eq!(returns.len(), 1, "one changed return line: {report}");
        let finding = (*returns.first().ok_or("missing finding")?).clone();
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
    ] {
        assert_eq!(
            class_for(old, new, body)?,
            "exposed",
            "{old} -> {new}: {body}"
        );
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
        // The length of a stringified value is not in this list: rule
        // #18185 reads it (`typescript_exact_lossy_actual`).
    ] {
        assert_eq!(
            class_for(old, new, body)?,
            "exposed",
            "{old} -> {new}: {body}"
        );
    }
    Ok(())
}

fn class_for_owners(owner_old: &str, owner_new: &str, body: &str) -> Result<String, String> {
    let workspace = Workspace::with_owners(owner_old, owner_new, body)?;
    let finding = workspace.finding()?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing class: {finding}"))
}

#[test]
fn a_name_that_starts_with_return_is_not_the_return_statement() -> Result<(), String> {
    // A parameter named `returnValue` stands before the body opens. The sole
    // `return` is still direct, so the equal `.length` is no witness.
    let owner = |literal: &str| {
        format!("export function f(returnValue: string): any {{\n  return {literal};\n}}\n")
    };
    assert_ne!(
        class_for_owners(
            &owner("\"user\""),
            &owner("\"mate\""),
            "  expect(f(\"bo\").length).toBe(4);"
        )?,
        "exposed"
    );
    // A local named `returnCode` stands directly in the body; the `return`
    // is inside a block, which this rule does not compute. Other rules see
    // that the two literals start with the same letter (#20317, #20428).
    let owner = |literal: &str| {
        format!(
            "export function f(name: string): any {{\n  const returnCode = 1;\n  if (name) {{\n    return {literal};\n  }}\n}}\n"
        )
    };
    assert_ne!(
        class_for_owners(
            &owner("\"user\""),
            &owner("\"uber\""),
            "  expect(f(\"bo\")[0]).toBe(\"u\");"
        )?,
        "exposed"
    );
    // An index on which the literals differ keeps the credit.
    assert_eq!(
        class_for_owners(
            &owner("\"user\""),
            &owner("\"uber\""),
            "  expect(f(\"bo\")[1]).toBe(\"b\");"
        )?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_return_without_its_closing_semicolon_keeps_its_credit() -> Result<(), String> {
    // The expression continues on the next line: `.slice(1)` makes the
    // first element `"b"` before and `"c"` after, so `[0]` tells them apart.
    let owner = |literal: &str| {
        format!("export function f(name: string): any {{\n  return {literal}\n    .slice(1);\n}}\n")
    };
    assert_eq!(
        class_for_owners(
            &owner(ARRAY_OLD),
            &owner(ARRAY_NEW),
            "  expect(f(\"x\")[0]).toBe(\"b\");"
        )?,
        "exposed"
    );
    // The same literals closed by `;` are the whole returned value.
    assert_eq!(
        class_for(ARRAY_OLD, ARRAY_NEW, "  expect(f(\"x\")[0]).toBe(\"a\");")?,
        "weakly_exposed"
    );
    Ok(())
}

#[test]
fn a_second_changed_line_in_the_owner_keeps_the_credit() -> Result<(), String> {
    // The same edit removes an earlier `return` and changes the fallback
    // literal. The old answer for "bo" came from the removed line, so the
    // fallback pair (equal first elements) says nothing about what the test
    // read: `[0]` was "admin" before and is "user" after. The read is an
    // index because rule #18185 reads `.length` of a changed array literal
    // on its own.
    let old = "export function f(name: string): any {\n  if (name === \"bo\") return [\"admin\", \"staff\"];\n  return [\"user\", \"a\"];\n}\n";
    let new = "export function f(name: string): any {\n  if (!name) throw new Error(\"missing name\");\n  return [\"user\", \"b\"];\n}\n";
    assert_eq!(
        class_for_owners(old, new, "  expect(f(\"bo\")[0]).toBe(\"admin\");")?,
        "exposed"
    );
    // Control: the fallback alone changes, so the equal element is no witness.
    let old = "export function f(name: string): any {\n  if (!name) throw new Error(\"missing name\");\n  return [\"user\", \"a\"];\n}\n";
    assert_ne!(
        class_for_owners(old, new, "  expect(f(\"bo\")[0]).toBe(\"user\");")?,
        "exposed"
    );
    Ok(())
}

#[test]
fn an_old_line_that_reads_only_known_names_decides() -> Result<(), String> {
    // `v` and `filter` are the old line's own, so it can stand in the new
    // owner. It gives `[5]` there: the test tells it from the new line (#21242).
    let owner = |body: &str| {
        format!(
            "const uniq = (xs: any[]) => [...new Set(xs)];\n\nexport function f(xs: any[]): any {{\n{body}\n}}\n"
        )
    };
    let all = "  const all = [...xs, 1, 0];";
    assert_eq!(
        class_for_owners(
            &owner(&format!(
                "  if (xs.length > 1) return 8;\n{all}\n  return all.filter((v: any) => v > 1);"
            )),
            &owner(&format!("  // Once.\n{all}\n  return uniq(all);")),
            "  expect(f([5])).toEqual([5, 1, 0]);",
        )?,
        "exposed"
    );
    Ok(())
}
