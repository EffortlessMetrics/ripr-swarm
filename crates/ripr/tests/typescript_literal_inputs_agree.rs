//! RIPR-SPEC-0243 rule 18 / #17985: a changed `return` expression is not
//! credited when every asserted literal call evaluates to the same value on
//! the old and the new expression, for boolean rows (`&&` against `||`) and
//! for the case and trim methods of a string.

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

/// One owner `f(<params>)` whose body is `return <new>;`, changed from
/// `return <old>;`, and one test with `body`.
fn class_for(params: &str, old: &str, new: &str, body: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    assert_ne!(old, new, "the seeded change must differ");
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-ts-literal-inputs-agree-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let head = format!("export function f({params}) {{");
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
    )?;
    write_file(root, "src/m.ts", &format!("{head}\n  return {new};\n}}\n"))?;
    write_file(
        root,
        "test/m.test.ts",
        &format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ f }} from '../src/m';\n\nit('t', () => {{\n{body}\n}});\n"
        ),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,3 +1,3 @@\n {head}\n-  return {old};\n+  return {new};\n }}\n"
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
    // Fixture construction: the changed statement is the return on line 2
    // and the test relates to the owner with an exact assertion.
    assert_eq!(finding["probe"]["file"], "src/m.ts", "{finding}");
    assert_eq!(finding["probe"]["line"], 2, "{finding}");
    assert_eq!(
        finding["related_tests"][0]["oracle_strength"], "strong",
        "extraction still sees an exact assertion: {finding}"
    );
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing class: {finding}"))
}

const FLAGS: &str = "a: boolean, b: boolean";
const TEXT: &str = "s: string";

#[test]
fn rows_on_which_both_operators_agree_are_not_credited() -> Result<(), String> {
    for (old, new, body) in [
        (
            "a && b",
            "a || b",
            "  expect(f(true, true)).toBe(true);\n  expect(f(false, false)).toBe(false);",
        ),
        ("a || b", "a && b", "  expect(f(true, true)).toBe(true);"),
        ("a && !b", "a", "  expect(f(true, false)).toBe(true);"),
    ] {
        assert_eq!(
            class_for(FLAGS, old, new, body)?,
            "weakly_exposed",
            "{old} -> {new}: {body}"
        );
    }
    Ok(())
}

#[test]
fn a_row_on_which_the_operators_differ_keeps_exposed() -> Result<(), String> {
    for (old, new, body) in [
        ("a && b", "a || b", "  expect(f(true, false)).toBe(false);"),
        (
            "a && b",
            "a || b",
            "  expect(f(true, true)).toBe(true);\n  expect(f(true, false)).toBe(false);",
        ),
        ("a || b", "a && b", "  expect(f(false, true)).toBe(true);"),
        ("a && !b", "a && b", "  expect(f(true, true)).toBe(false);"),
    ] {
        assert_eq!(
            class_for(FLAGS, old, new, body)?,
            "exposed",
            "{old} -> {new}: {body}"
        );
    }
    Ok(())
}

#[test]
fn a_string_method_at_its_fixed_point_is_not_credited() -> Result<(), String> {
    for (old, new, body) in [
        (
            "s.toLowerCase()",
            "s",
            "  expect(f(\"abc\")).toBe(\"abc\");",
        ),
        (
            "s.toUpperCase()",
            "s",
            "  expect(f(\"ABC\")).toBe(\"ABC\");",
        ),
        (
            "s.toLowerCase()",
            "s",
            "  expect(f(\"ab c1\")).toBe(\"ab c1\");",
        ),
        (
            "s.toLowerCase()",
            "s.toUpperCase()",
            r#"  expect(f("123")).toBe("123");"#,
        ),
        (
            "s.trim()",
            "s.trimEnd()",
            "  expect(f(\"a \")).toBe(\"a\");",
        ),
    ] {
        assert_eq!(
            class_for(TEXT, old, new, body)?,
            "weakly_exposed",
            "{old} -> {new}: {body}"
        );
    }
    Ok(())
}

#[test]
fn a_string_input_the_method_changes_keeps_exposed() -> Result<(), String> {
    for (old, new, body) in [
        (
            "s.toLowerCase()",
            "s",
            "  expect(f(\"ABC\")).toBe(\"abc\");",
        ),
        (
            "s.toLowerCase()",
            "s",
            "  expect(f(\"abc\")).toBe(\"abc\");\n  expect(f(\"Abc\")).toBe(\"abc\");",
        ),
        (
            "s.toUpperCase()",
            "s.toLowerCase()",
            "  expect(f(\"Ab\")).toBe(\"AB\");",
        ),
        ("s.trim()", "s", "  expect(f(\" a \")).toBe(\"a\");"),
        (
            "s.toLowerCase() + \"!\"",
            "s + \"!\"",
            "  expect(f(\"Ab\")).toBe(\"ab!\");",
        ),
    ] {
        assert_eq!(
            class_for(TEXT, old, new, body)?,
            "exposed",
            "{old} -> {new}: {body}"
        );
    }
    Ok(())
}

/// What the evaluator does not read keeps the verdict: a character outside
/// printable ASCII, and an argument that is not a literal.
#[test]
fn an_input_the_evaluator_cannot_read_keeps_exposed() -> Result<(), String> {
    for body in [
        "  expect(f(\"\u{c0}B\")).toBe(\"\u{e0}b\");",
        "  const v = \"ABC\";\n  expect(f(v)).toBe(\"abc\");",
    ] {
        assert_eq!(
            class_for(TEXT, "s.toLowerCase()", "s", body)?,
            "exposed",
            "{body}"
        );
    }
    Ok(())
}
