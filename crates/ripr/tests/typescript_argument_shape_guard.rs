//! RIPR-SPEC-0243 / #17978: the unentered-guard reader (#8569) also reads a
//! guard on the length of a text or array literal argument, and a guard that
//! compares an object, array or function literal argument with `null`,
//! `undefined` or another primitive, or tests it for truthiness. A call whose
//! literal argument provably leaves the guard unmet is not credit for the
//! line inside it; a call that enters it, or anything the reader cannot
//! evaluate, keeps the verdict.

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

/// A whole-file unified diff between two texts that differ in one line.
fn one_line_diff(before: &str, after: &str) -> Result<(String, usize), String> {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    if old.len() != new.len() {
        return Err("the two versions must have the same line count".to_string());
    }
    let changed: Vec<usize> = (0..old.len()).filter(|at| old[*at] != new[*at]).collect();
    let [at] = changed.as_slice() else {
        return Err(format!("expected one changed line, found {changed:?}"));
    };
    let mut diff = format!(
        "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,{} +1,{} @@\n",
        old.len(),
        new.len()
    );
    for (index, line) in old.iter().enumerate() {
        if index == *at {
            diff.push_str(&format!("-{line}\n+{}\n", new[index]));
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    Ok((diff, at + 1))
}

/// The class `ripr check` reports for the one changed line of `f`, with
/// `body` as the statements of the only test.
fn class(before: &str, after: &str, body: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-ts-argument-shape-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let (diff, line) = one_line_diff(before, after)?;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"name":"probe","type":"module","devDependencies":{"vitest":"^3.2.4"}}"#,
    )?;
    write_file(root, "src/m.ts", after)?;
    write_file(
        root,
        "test/m.test.ts",
        &format!(
            "import {{ it, expect }} from \"vitest\";\nimport {{ f }} from \"../src/m\";\n\nit(\"t\", () => {{\n{body}\n}});\n"
        ),
    )?;
    write_file(root, "change.diff", &diff)?;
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
    // Fixture construction: the probe is the changed line of `src/m.ts`, and
    // extraction relates the test with an exact assertion.
    assert_eq!(finding["probe"]["file"], "src/m.ts", "{finding}");
    assert_eq!(finding["probe"]["line"], line, "{finding}");
    assert_eq!(
        finding["related_tests"][0]["oracle_strength"], "strong",
        "extraction still sees an exact assertion: {finding}"
    );
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing class: {finding}"))
}

const TEXT_EMPTY: &str = "export function f(s: string): number {\n  if (s.length === 0) {\n    return 0;\n  }\n  return s.length;\n}\n";
const TEXT_LONG: &str = "export function f(s: string): number {\n  if (s.length > 2) {\n    return 9;\n  }\n  return s.length;\n}\n";
const LIST_EMPTY: &str = "export function f(xs: number[]): number {\n  if (xs.length === 0) {\n    return -1;\n  }\n  return xs[0];\n}\n";
const NULL_GUARD: &str = "export function f(u: { name: string } | null): string {\n  if (u === null) {\n    return \"anon\";\n  }\n  return u.name;\n}\n";
const FALSY_GUARD: &str = "export function f(u?: { name: string }): string {\n  if (!u) {\n    return \"anon\";\n  }\n  return u.name;\n}\n";
const LOOSE_GUARD: &str = "export function f(u: { name: string } | null): string {\n  if (u == undefined) {\n    return \"anon\";\n  }\n  return u.name;\n}\n";

/// Each owner before its edit, and after it.
fn cases() -> [(&'static str, String); 6] {
    [
        (TEXT_EMPTY, TEXT_EMPTY.replace("return 0;", "return 1;")),
        (TEXT_LONG, TEXT_LONG.replace("return 9;", "return 8;")),
        (LIST_EMPTY, LIST_EMPTY.replace("return -1;", "return -2;")),
        (NULL_GUARD, NULL_GUARD.replace("anon", "nobody")),
        (FALSY_GUARD, FALSY_GUARD.replace("anon", "nobody")),
        (LOOSE_GUARD, LOOSE_GUARD.replace("anon", "nobody")),
    ]
}

#[test]
fn a_literal_argument_that_leaves_the_guard_unmet_is_not_credited() -> Result<(), String> {
    let [
        text_empty,
        text_long,
        list_empty,
        null_guard,
        falsy_guard,
        loose_guard,
    ] = cases();
    for (name, (before, after), body) in [
        (
            "text length, non-empty text",
            &text_empty,
            "  expect(f(\"abc\")).toBe(3);",
        ),
        (
            "text length, short text",
            &text_long,
            "  expect(f(\"ab\")).toBe(2);",
        ),
        (
            "array length, non-empty array",
            &list_empty,
            "  expect(f([4, 5])).toBe(4);",
        ),
        (
            "strict null comparison, object argument",
            &null_guard,
            "  expect(f({ name: \"bo\" })).toBe(\"bo\");",
        ),
        (
            "negated truthiness, object argument",
            &falsy_guard,
            "  expect(f({ name: \"bo\" })).toBe(\"bo\");",
        ),
        (
            "loose undefined comparison, object argument",
            &loose_guard,
            "  expect(f({ name: \"bo\" })).toBe(\"bo\");",
        ),
    ] {
        let class = class(before, after, body)?;
        assert_ne!(class, "exposed", "{name}: no call enters the guard");
        assert_eq!(class, "reachable_unrevealed", "{name}");
    }
    Ok(())
}

#[test]
fn a_call_that_enters_the_guard_keeps_credit() -> Result<(), String> {
    let [
        text_empty,
        text_long,
        list_empty,
        null_guard,
        falsy_guard,
        loose_guard,
    ] = cases();
    let trimmed = "export function f(s: string): number {\n  s = s.trim();\n  if (s.length === 0) {\n    return 0;\n  }\n  return s.length;\n}\n";
    let trimmed = (trimmed, trimmed.replace("return 0;", "return 1;"));
    let popped = "export function f(xs: number[]): number {\n  xs.pop();\n  if (xs.length === 0) {\n    return -1;\n  }\n  return xs[0];\n}\n";
    let popped = (popped, popped.replace("return -1;", "return -2;"));
    let rebound = "export function f(u: { name: string } | null): string {\n  u = null;\n  if (u === null) {\n    return \"anon\";\n  }\n  return \"x\";\n}\n";
    let rebound = (rebound, rebound.replace("anon", "nobody"));
    let callback = "export function f(cb: (() => number) | null): number {\n  if (cb) {\n    return cb() + 1;\n  }\n  return 0;\n}\n";
    let callback = (callback, callback.replace("+ 1", "+ 2"));
    for (name, (before, after), body) in [
        (
            "empty text enters the guard",
            &text_empty,
            "  expect(f(\"\")).toBe(0);",
        ),
        (
            "one call of two enters the guard",
            &text_empty,
            "  expect(f(\"abc\")).toBe(3);\n  expect(f(\"\")).toBe(0);",
        ),
        (
            "a text argument the reader cannot evaluate",
            &text_empty,
            "  const v = \"\";\n  expect(f(v)).toBe(0);",
        ),
        (
            "long text enters the guard",
            &text_long,
            "  expect(f(\"abc\")).toBe(9);",
        ),
        (
            "a rewritten text parameter is not the argument",
            &trimmed,
            "  expect(f(\"  \")).toBe(0);",
        ),
        (
            "empty array enters the guard",
            &list_empty,
            "  expect(f([])).toBe(-1);",
        ),
        (
            "an array with a spread is not counted",
            &list_empty,
            "  const e: number[] = [];\n  expect(f([...e])).toBe(-1);",
        ),
        (
            "an array the body shrinks before the guard",
            &popped,
            "  expect(f([4])).toBe(-1);",
        ),
        (
            "null enters the guard",
            &null_guard,
            "  expect(f(null)).toBe(\"anon\");",
        ),
        (
            "one call of two passes null",
            &null_guard,
            "  expect(f({ name: \"bo\" })).toBe(\"bo\");\n  expect(f(null)).toBe(\"anon\");",
        ),
        (
            "an object argument the reader cannot evaluate",
            &null_guard,
            "  const u = null;\n  expect(f(u)).toBe(\"anon\");",
        ),
        (
            "an omitted argument enters the falsy guard",
            &falsy_guard,
            "  expect(f()).toBe(\"anon\");",
        ),
        (
            "null enters the loose guard",
            &loose_guard,
            "  expect(f(null)).toBe(\"anon\");",
        ),
        (
            "a rebound object parameter is not the argument",
            &rebound,
            "  expect(f({ name: \"bo\" })).toBe(\"anon\");",
        ),
        (
            "a function argument enters a truthiness guard",
            &callback,
            "  expect(f(() => 4)).toBe(5);",
        ),
    ] {
        assert_eq!(class(before, after, body)?, "exposed", "{name}");
    }
    Ok(())
}

#[test]
fn only_a_known_string_position_can_exclude_the_guarded_line() -> Result<(), String> {
    let before = "export function f(qty: number, s: string): number {\n  let total = qty * 10;\n  if (s[0] === 'H') {\n    total = total / 2;\n  }\n  return total;\n}\n";
    let after = before.replace("total / 2", "total / 3");
    for (test, expected) in [
        ("  expect(f(6, 'NO')).toBe(60);", "reachable_unrevealed"),
        ("  expect(f(6, 'HALF')).toBe(30);", "exposed"),
        (
            "  expect(f(6, 'NO')).toBe(60);\n  expect(f(6, 'HALF')).toBe(30);",
            "exposed",
        ),
        ("  expect(f(6, '')).toBe(60);", "exposed"),
    ] {
        assert_eq!(class(before, &after, test)?, expected, "{test}");
    }
    Ok(())
}

#[test]
fn a_string_index_requires_the_original_binding_and_argument_position() -> Result<(), String> {
    for (parameters, prefix, args) in [
        ("s: string, extra = (s = 'HALF')", "", "6, 'NO'"),
        ("s: string", "eval(\"s = 'HALF'\");", "6, 'NO'"),
        (
            "unused: string, s: string",
            "",
            "6 as Extract<number, number>, 'NO', 'HALF'",
        ),
    ] {
        let before = format!(
            "export function f(qty: number, {parameters}): number {{\n  {prefix}\n  let total = qty * 10;\n  if (s[0] === 'H') {{\n    total = total / 2;\n  }}\n  return total;\n}}\n"
        );
        let after = before.replace("total / 2", "total / 3");
        let test = format!("  expect(f({args})).toBe(30);");
        assert_eq!(class(&before, &after, &test)?, "exposed", "{before}");
    }
    Ok(())
}
