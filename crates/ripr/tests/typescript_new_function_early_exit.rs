//! RIPR-SPEC-0243 / #22434: in a function the diff adds whole, a changed
//! last line that follows a first-level `if` whose arm always returns runs
//! only for a call that gets past that exit. When every related test call
//! passes literal inputs that take the exit, an exact assertion on those
//! calls is not credit for the line. #17978 reads early exits only for a
//! one-line edit, because in a wider hunk the exit's own condition may be
//! what changed; a wholly new function has no old side on which a call
//! could have got past it. A call that gets past the exit, an argument the
//! reader cannot evaluate, or an edit to a function that already existed
//! keeps the verdict.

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

/// The line every module starts with, so the added function is not the
/// whole file.
const KEPT: &str = "export const kept = 1;\n";

/// A unified diff for `src/m.ts`. With `before == None` the diff adds
/// `after` below [`KEPT`]; otherwise both versions follow [`KEPT`] and every
/// line that differs is replaced in one hunk.
fn diff(before: Option<&str>, after: &str) -> String {
    let new: Vec<&str> = after.lines().collect();
    let mut text =
        String::from("diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n");
    match before {
        None => {
            text.push_str(&format!("@@ -1,1 +1,{} @@\n", new.len() + 1));
            text.push_str(&format!(" {}", KEPT));
            for line in &new {
                text.push_str(&format!("+{line}\n"));
            }
        }
        Some(before) => {
            let old: Vec<&str> = before.lines().collect();
            text.push_str(&format!(
                "@@ -1,{} +1,{} @@\n {}",
                old.len() + 1,
                new.len() + 1,
                KEPT
            ));
            for line in &old {
                text.push_str(&format!("-{line}\n"));
            }
            for line in &new {
                text.push_str(&format!("+{line}\n"));
            }
        }
    }
    text
}

/// The class `ripr check` reports for the line of `src/m.ts` whose trimmed
/// text is `target`, with `body` as the statements of the only test.
fn class(before: Option<&str>, after: &str, target: &str, body: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-ts-new-fn-exit-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let module = format!("{KEPT}{after}");
    let line = module
        .lines()
        .position(|text| text.trim() == target)
        .map(|at| at + 1)
        .ok_or_else(|| format!("`{target}` is not a line of the module"))?;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"name":"probe","type":"module","devDependencies":{"vitest":"^3.2.4"}}"#,
    )?;
    write_file(root, "src/m.ts", &module)?;
    write_file(
        root,
        "test/m.test.ts",
        &format!(
            "import {{ it, expect }} from \"vitest\";\nimport {{ f }} from \"../src/m\";\n\nit(\"t\", () => {{\n{body}\n}});\n"
        ),
    )?;
    write_file(root, "change.diff", &diff(before, after))?;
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
    let finding = findings
        .iter()
        .find(|finding| finding["probe"]["line"] == line)
        .ok_or_else(|| format!("no finding on line {line}: {report}"))?;
    // Fixture construction: the probe is the target line of `src/m.ts`, and
    // extraction relates the test with an exact assertion.
    assert_eq!(finding["probe"]["file"], "src/m.ts", "{finding}");
    assert_eq!(
        finding["related_tests"][0]["oracle_strength"], "strong",
        "extraction still sees an exact assertion: {finding}"
    );
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing class: {finding}"))
}

const BRACED: &str = "export function f(x: number): number {\n  if (x < 0) {\n    return 0;\n  }\n  return x * 2;\n}\n";
const TEXT_TEST: &str = "export function f(s: string): string {\n  if (!s.includes(\"?\")) {\n    return s;\n  }\n  return s.split(\"?\")[0];\n}\n";
const TWO_INLINE: &str = "export function f(x: number): string {\n  if (x === 1) return \"one\";\n  if (x === 2) return \"two\";\n  return \"many\";\n}\n";
const ONE_INLINE: &str = "export function f(x: number): string {\n  if (x === 1) return \"one\";\n  return x + \"s\";\n}\n";

#[test]
fn a_new_last_line_every_call_leaves_before_is_not_credited() -> Result<(), String> {
    for (name, source, target, body) in [
        (
            "braced guard",
            BRACED,
            "return x * 2;",
            "  expect(f(-4)).toBe(0);",
        ),
        (
            "a string test with `?` in its literal",
            TEXT_TEST,
            "return s.split(\"?\")[0];",
            "  expect(f(\"ab\")).toBe(\"ab\");",
        ),
        (
            "the second of two inline exits",
            TWO_INLINE,
            "return \"many\";",
            "  expect(f(2)).toBe(\"two\");",
        ),
        (
            "one inline exit",
            ONE_INLINE,
            "return x + \"s\";",
            "  expect(f(1)).toBe(\"one\");",
        ),
    ] {
        let class = class(None, source, target, body)?;
        assert_ne!(class, "exposed", "{name}: every call takes the early exit");
        assert_eq!(class, "reachable_unrevealed", "{name}");
    }
    Ok(())
}

#[test]
fn a_new_line_a_call_reaches_keeps_credit() -> Result<(), String> {
    let hoisted = "export function f(x: number): string {\n  const tag = h();\n  if (x < 10) {\n    return tag;\n  }\n  function h() { return \"big\"; }\n  return \"x\" + x;\n}\n";
    for (name, source, target, body) in [
        (
            "the call passes the guard",
            BRACED,
            "return x * 2;",
            "  expect(f(4)).toBe(8);",
        ),
        (
            "the call enters the guard",
            BRACED,
            "return 0;",
            "  expect(f(-4)).toBe(0);",
        ),
        (
            "one call of two passes the guard",
            BRACED,
            "return x * 2;",
            "  expect(f(-4)).toBe(0);\n  expect(f(4)).toBe(8);",
        ),
        (
            "a string the guard lets through",
            TEXT_TEST,
            "return s.split(\"?\")[0];",
            "  expect(f(\"a?b\")).toBe(\"a\");",
        ),
        (
            "the line after both inline exits",
            TWO_INLINE,
            "return \"many\";",
            "  expect(f(3)).toBe(\"many\");",
        ),
        (
            "a hoisted function runs before the exit",
            hoisted,
            "function h() { return \"big\"; }",
            "  expect(f(5)).toBe(\"big\");",
        ),
    ] {
        assert_eq!(class(None, source, target, body)?, "exposed", "{name}");
    }
    // Running the owner reads `n` as 1, which leaves at the guard, so no
    // assertion comes to the last line (#20873).
    let body = "  const n = Number(\"1\");\n  expect(f(n)).toBe(\"one\");";
    assert_eq!(
        class(None, ONE_INLINE, "return x + \"s\";", body)?,
        "reachable_unrevealed"
    );
    Ok(())
}

/// The same lines in a function that already existed, edited together with
/// its guard, keep #17978's one-line limit: the old guard may have let the
/// call through.
#[test]
fn an_edited_guard_and_last_line_of_an_old_function_keep_the_verdict() -> Result<(), String> {
    let before = "export function f(x: number): number {\n  if (x < -10) {\n    return 0;\n  }\n  return x * 3;\n}\n";
    assert_eq!(
        class(
            Some(before),
            BRACED,
            "return x * 2;",
            "  expect(f(-4)).toBe(0);"
        )?,
        "exposed"
    );
    Ok(())
}
