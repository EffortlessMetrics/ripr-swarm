//! RIPR-SPEC-0250 rule 1 / #17983: a `toEqual` / `toStrictEqual` whose
//! expected literal holds an asymmetric matcher, or spreads the value under
//! test, pins only the keys it writes as scalar literals.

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

const OWNER: &str = "export function build(name: string, age: number) {\n  return {\n    name: name,\n    adult: age >= 18,\n    level: age * 3,\n  };\n}\n";

const DIFF: &str = "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -2,6 +2,6 @@ export function build(name: string, age: number) {\n   return {\n     name: name,\n     adult: age >= 18,\n-    level: age * 2,\n+    level: age * 3,\n   };\n }\n";

/// What `ripr check` reads for the `level` change under one test body.
struct Reading {
    class: String,
    oracle_kind: String,
}

fn read(body: &str) -> Result<Reading, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-ts-equal-partial-{}-{}",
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
        r#"{"name":"probe","type":"module","devDependencies":{"vitest":"^3.2.4"},"scripts":{"test":"vitest run"}}"#,
    )?;
    write_file(root, "src/m.ts", OWNER)?;
    write_file(
        root,
        "test/m.test.ts",
        &format!(
            "import {{ it, expect }} from \"vitest\";\nimport {{ build }} from \"../src/m\";\n\nit(\"t\", () => {{\n{body}\n}});\n"
        ),
    )?;
    write_file(root, "change.diff", DIFF)?;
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
    assert_eq!(findings.len(), 1, "one changed line: {report}");
    let finding = findings.first().ok_or("missing finding")?;
    // Fixture construction: the changed line is the `level` field on line 5
    // and the one test relates to the owner by a direct call.
    assert_eq!(finding["probe"]["file"], "src/m.ts", "{finding}");
    assert_eq!(finding["probe"]["line"], 5, "{finding}");
    let related = finding["related_tests"]
        .as_array()
        .ok_or_else(|| format!("missing related tests: {finding}"))?;
    assert_eq!(related.len(), 1, "{finding}");
    assert_eq!(
        related[0]["relation_reason"], "direct_owner_call",
        "{finding}"
    );
    let oracle_kind = related[0]["oracle_kind"]
        .as_str()
        .ok_or_else(|| format!("missing oracle kind: {finding}"))?;
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("missing class: {finding}"))?;
    Ok(Reading {
        class: class.to_string(),
        oracle_kind: oracle_kind.to_string(),
    })
}

fn assert_weak(body: &str) -> Result<(), String> {
    let reading = read(body)?;
    assert_eq!(reading.class, "weakly_exposed", "{body}");
    assert_eq!(reading.oracle_kind, "relational_check", "{body}");
    Ok(())
}

fn assert_exposed(body: &str) -> Result<(), String> {
    let reading = read(body)?;
    assert_eq!(reading.class, "exposed", "{body}");
    Ok(())
}

#[test]
fn a_matcher_on_the_changed_field_does_not_pin_it() -> Result<(), String> {
    for expected in [
        "{ name: \"bo\", adult: true, level: expect.any(Number) }",
        "{ name: \"bo\", adult: true, level: expect.anything() }",
        "{ name: \"bo\", adult: true, level: expect.closeTo(80, -2) }",
        "{\n    name: \"bo\",\n    adult: true,\n    level: expect.any(Number),\n  }",
        // A later write of the key replaces the literal.
        "{ level: 80, name: \"bo\", adult: true, level: expect.any(Number) }",
        // A computed key may be any key.
        "{ level: 80, [\"lev\" + \"el\"]: expect.any(Number), name: \"bo\", adult: true }",
    ] {
        for matcher in ["toEqual", "toStrictEqual"] {
            assert_weak(&format!(
                "  expect(build(\"bo\", 40)).{matcher}({expected});"
            ))?;
        }
    }
    Ok(())
}

#[test]
fn a_matcher_inside_an_array_expected_does_not_pin_the_changed_field() -> Result<(), String> {
    assert_weak(
        "  expect([build(\"bo\", 40)]).toEqual([expect.objectContaining({ name: \"bo\" })]);",
    )
}

#[test]
fn an_expected_that_spreads_the_value_under_test_does_not_pin_it() -> Result<(), String> {
    for body in [
        "  const got = build(\"bo\", 40);\n  expect(got).toEqual({ ...got, name: \"bo\" });",
        "  expect(build(\"bo\", 40)).toEqual({ ...build(\"bo\", 40), name: \"bo\" });",
        // The spread comes last, so it replaces the literal written first.
        "  const got = build(\"bo\", 40);\n  expect(got).toEqual({ level: 80, ...got });",
    ] {
        assert_weak(body)?;
    }
    Ok(())
}

#[test]
fn a_literal_on_the_changed_field_still_pins_it() -> Result<(), String> {
    for body in [
        // No unpinned part: main's reading.
        "  expect(build(\"bo\", 40)).toEqual({ name: \"bo\", adult: true, level: 80 });",
        // The matcher sits on another field.
        "  expect(build(\"bo\", 40)).toEqual({ name: expect.any(String), adult: true, level: 80 });",
        "  expect(build(\"bo\", 40)).toStrictEqual({ name: expect.any(String), adult: true, level: 80 });",
        // The literal is written after the spread, so it holds.
        "  const got = build(\"bo\", 40);\n  expect(got).toEqual({ ...got, level: 80 });",
    ] {
        assert_exposed(body)?;
    }
    Ok(())
}

#[test]
fn a_spread_of_an_unrelated_object_keeps_the_exact_reading() -> Result<(), String> {
    assert_exposed(
        "  const base = { name: \"bo\", adult: true };\n  expect(build(\"bo\", 40)).toEqual({ ...base, level: 80 });",
    )
}
