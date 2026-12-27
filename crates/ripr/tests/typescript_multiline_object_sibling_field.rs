//! RIPR-SPEC-0243 rule 24 / #17981: a field of a returned object literal
//! written one field per line is the same changed field as in the one-line
//! spelling, so a read of an untouched sibling field does not witness it.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const PLAIN: &str = "export function mk(name: string) {\n  return {\n    id: 1,\n    name: name,\n    role: \"user\",\n    tags: [\"a\", \"b\"],\n  };\n}\n";
const WRAPPED: &str = "export function mk(name: string) {\n  return ({\n    id: 1,\n    name: name,\n    role: \"user\",\n    tags: [\"a\", \"b\"],\n  });\n}\n";
const COMMENTED: &str = "export function mk(name: string) {\n  return {\n    // the id\n    id: 1, // first\n    name: name,\n    role: \"user\",\n    tags: [\"a\", \"b\"],\n  };\n}\n";
const NESTED_VALUE: &str = "export function mk(name: string) {\n  return {\n    id: 1,\n    name: name,\n    role: \"user\",\n    tags: [\n      \"a\",\n      \"b\",\n    ],\n  };\n}\n";
const ARROW_BODY: &str =
    "export const mk = (name: string) => ({\n  id: 1,\n  name: name,\n  role: \"user\",\n});\n";
const BRANCH: &str = "export function mk(name: string) {\n  if (name === \"zz\") {\n    return { id: 0, name: \"none\", role: \"x\" };\n  } else {\n    return {\n      id: 1,\n      name: name,\n      role: \"user\",\n    };\n  }\n}\n";
const INNER_FUNCTION: &str = "export function mk(name: string) {\n  const inner = () => {\n    return {\n      id: 1,\n      name: name,\n      role: \"user\",\n    };\n  };\n  const o = inner();\n  return { name: o.role, id: 2 };\n}\n";
const WRITES_BINDING: &str = "export function mk(name: string) {\n  let role = \"\";\n  return {\n    id: 1,\n    role: (role = \"user\"),\n    name: name + \"-\" + role,\n  };\n}\n";
const CALL_WRITES: &str = "let role = \"\";\nfunction set(r: string) {\n  role = r;\n  return r;\n}\nexport function mk(name: string) {\n  return {\n    id: 1,\n    role: set(\"user\"),\n    name: name + \"-\" + role,\n  };\n}\n";
const ASSIGNED_ARROW: &str = "export function mk(name: string) {\n  let inner: any;\n  if (name) inner = () => {\n    return {\n      id: 1,\n      name: name,\n      role: \"user\",\n    };\n  };\n  const o = inner();\n  return { name: o.role, id: 2 };\n}\n";
const SPREAD: &str = "const extra = { z: 1 };\nexport function mk(name: string) {\n  return {\n    ...extra,\n    name: name,\n    role: \"user\",\n  };\n}\n";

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
    fn new(owner_old: &str, body: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
        let root = parent.join(format!(
            "ripr-ts-multiline-object-field-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
        let workspace = Self(root);
        let root = &workspace.0;
        let owner_new = owner_old.replacen("\"user\"", "\"member\"", 1);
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
                "import {{ expect, it }} from 'vitest';\nimport {{ mk }} from '../src/m';\nit('t', () => {{\n{body}\n}});\n"
            ),
        )?;
        write_file(
            root,
            "change.diff",
            &whole_file_diff(owner_old, &owner_new)?,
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
        // Fixture construction: the probe is the changed `role` field line of
        // the owner, and the one test relates to it with an exact assertion.
        assert_eq!(finding["probe"]["file"], "src/m.ts", "{finding}");
        let expression = finding["probe"]["expression"].as_str().unwrap_or_default();
        assert!(
            expression.contains("role:") && expression.contains("\"member\""),
            "the probe is the changed field: {finding}"
        );
        assert_eq!(
            finding["related_tests"][0]["oracle_strength"], "strong",
            "extraction still sees an exact assertion: {finding}"
        );
        Ok(finding)
    }
}

fn class_for(owner_old: &str, body: &str) -> Result<String, String> {
    let workspace = Workspace::new(owner_old, body)?;
    let finding = workspace.finding()?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing class: {finding}"))
}

const READS_SIBLING: &str = "  expect(mk(\"bo\").name).toBe(\"bo\");";
const READS_CHANGED: &str = "  expect(mk(\"bo\").role).toBe(\"user\");";

#[test]
fn a_sibling_field_read_does_not_witness_a_field_on_its_own_line() -> Result<(), String> {
    for (layout, owner) in [
        ("plain", PLAIN),
        ("parenthesized", WRAPPED),
        ("comment lines", COMMENTED),
        ("a later value over several lines", NESTED_VALUE),
        ("arrow body", ARROW_BODY),
        ("inside an else block", BRANCH),
    ] {
        assert_eq!(
            class_for(owner, READS_SIBLING)?,
            "weakly_exposed",
            "{layout}"
        );
    }
    Ok(())
}

#[test]
fn a_read_of_the_changed_field_keeps_its_credit_in_every_layout() -> Result<(), String> {
    for (layout, owner) in [
        ("plain", PLAIN),
        ("parenthesized", WRAPPED),
        ("comment lines", COMMENTED),
        ("a later value over several lines", NESTED_VALUE),
        ("arrow body", ARROW_BODY),
        ("inside an else block", BRANCH),
        ("spread sibling", SPREAD),
    ] {
        assert_eq!(class_for(owner, READS_CHANGED)?, "exposed", "{layout}");
    }
    Ok(())
}

#[test]
fn whole_result_and_alias_reads_of_the_changed_field_keep_their_credit() -> Result<(), String> {
    for body in [
        "  expect(mk(\"bo\")).toEqual({ id: 1, name: \"bo\", role: \"user\", tags: [\"a\", \"b\"] });",
        "  expect(mk(\"bo\")).toMatchObject({ role: \"user\" });",
        "  expect(JSON.stringify(mk(\"bo\"))).toBe('{\"id\":1,\"name\":\"bo\",\"role\":\"user\",\"tags\":[\"a\",\"b\"]}');",
        "  expect(mk(\"bo\")[\"role\"]).toBe(\"user\");",
        "  const r = mk(\"bo\");\n  expect(r.role).toBe(\"user\");",
        "  expect(mk(\"bo\").name).toBe(\"bo\");\n  expect(mk(\"bo\").role).toBe(\"user\");",
    ] {
        assert_eq!(class_for(PLAIN, body)?, "exposed", "{body}");
    }
    Ok(())
}

#[test]
fn a_literal_that_is_not_plainly_the_owners_result_keeps_the_existing_reading() -> Result<(), String>
{
    // The inner arrow's literal is remapped before it leaves the owner:
    // `mk().name` is the changed `role`, so this assertion does see the change.
    assert_eq!(
        class_for(INNER_FUNCTION, "  expect(mk(\"bo\").name).toBe(\"user\");")?,
        "exposed"
    );
    // The changed value writes a binding a later field reads.
    assert_eq!(
        class_for(
            WRITES_BINDING,
            "  expect(mk(\"bo\").name).toBe(\"bo-user\");"
        )?,
        "exposed"
    );
    // The changed value is a call whose effect a later field reads.
    assert_eq!(
        class_for(CALL_WRITES, "  expect(mk(\"bo\").name).toBe(\"bo-user\");")?,
        "exposed"
    );
    // An arrow assigned under an `if` is not a control-flow block.
    assert_eq!(
        class_for(ASSIGNED_ARROW, "  expect(mk(\"bo\").name).toBe(\"user\");")?,
        "exposed"
    );
    Ok(())
}
