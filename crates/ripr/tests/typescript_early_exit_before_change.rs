//! RIPR-SPEC-0243 / #17978: a changed line that follows a first-level `if`
//! whose arm always returns or throws only runs for a call that gets past
//! that early exit. When every related test call passes literal inputs that
//! take the exit, an exact assertion on those calls is not credit for the
//! line; a call that gets past it, or anything the reader cannot evaluate,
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
        "ripr-ts-early-exit-{}-{}",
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

const BRACED: &str = "export function f(p: number): string {\n  if (p < 10) {\n    return \"base\" + p;\n  }\n  return \"big\" + p;\n}\n";
const BRACELESS: &str = "export function f(p: number): string {\n  if (p < 10) return \"base\" + p;\n  return \"big\" + p;\n}\n";
const TWO_EXITS: &str = "export function f(p: number, q: number): string {\n  if (p < 10) {\n    return \"base\" + p;\n  }\n  if (q > 0) {\n    return \"big\" + p;\n  }\n  return \"none\";\n}\n";
const TEXT_GUARD: &str = "export function f(p: string): string {\n  if (p === \"a\") {\n    return \"A\";\n  }\n  return p + \"!\";\n}\n";

fn upper_big(source: &str) -> String {
    source.replace("\"big\"", "\"BIG\"")
}

#[test]
fn a_line_after_an_early_exit_every_call_takes_is_not_credited() -> Result<(), String> {
    for (name, before, after, body) in [
        (
            "braced arm",
            BRACED,
            upper_big(BRACED),
            "  expect(f(5)).toBe(\"base5\");",
        ),
        (
            "braceless arm",
            BRACELESS,
            upper_big(BRACELESS),
            "  expect(f(5)).toBe(\"base5\");",
        ),
        (
            "an arm entered only past the first exit",
            TWO_EXITS,
            upper_big(TWO_EXITS),
            "  expect(f(5, 1)).toBe(\"base5\");",
        ),
        (
            "the second of two exits is taken",
            TWO_EXITS,
            TWO_EXITS.replace("none", "NONE"),
            "  expect(f(50, 1)).toBe(\"big50\");",
        ),
        (
            "text comparison",
            TEXT_GUARD,
            TEXT_GUARD.replace('!', "?"),
            "  expect(f(\"a\")).toBe(\"A\");",
        ),
    ] {
        let class = class(before, &after, body)?;
        assert_ne!(class, "exposed", "{name}: every call takes the early exit");
        assert_eq!(class, "reachable_unrevealed", "{name}");
    }
    Ok(())
}

#[test]
fn a_call_that_gets_past_the_early_exit_keeps_credit() -> Result<(), String> {
    let reassigned = "export function f(p: number): string {\n  p = p * 100;\n  if (p < 10) {\n    return \"base\" + p;\n  }\n  return \"big\" + p;\n}\n";
    let not_an_exit = "export function f(p: number): string {\n  if (p < 10) {\n    console.log(p);\n  }\n  return \"big\" + p;\n}\n";
    let nested_exit = "export function f(p: number): string {\n  if (p < 10) {\n    if (p < 0) {\n      return \"neg\";\n    }\n  }\n  return \"big\" + p;\n}\n";
    let throwing = "export function f(p: number): string {\n  if (p > 100) {\n    throw new Error(\"too big\");\n  }\n  return \"big\" + p;\n}\n";
    let hoisted = "export function f(p: number): string {\n  const tag = h();\n  if (p < 10) {\n    return tag;\n  }\n  function h() { return \"big\"; }\n  return \"x\" + p;\n}\n";
    for (name, before, after, body) in [
        (
            "the call passes the guard",
            BRACED,
            upper_big(BRACED),
            "  expect(f(50)).toBe(\"big50\");",
        ),
        (
            "the boundary input passes the guard",
            BRACED,
            upper_big(BRACED),
            "  expect(f(10)).toBe(\"big10\");",
        ),
        (
            "one call of two passes the guard",
            BRACED,
            upper_big(BRACED),
            "  expect(f(5)).toBe(\"base5\");\n  expect(f(50)).toBe(\"big50\");",
        ),
        (
            "an argument the reader cannot evaluate",
            BRACED,
            upper_big(BRACED),
            "  const n = 50;\n  expect(f(n)).toBe(\"big50\");",
        ),
        (
            "braceless, the call passes the guard",
            BRACELESS,
            upper_big(BRACELESS),
            "  expect(f(50)).toBe(\"big50\");",
        ),
        (
            "a rewritten parameter is not the argument",
            reassigned,
            upper_big(reassigned),
            "  expect(f(5)).toBe(\"big500\");",
        ),
        (
            "an arm that does not exit",
            not_an_exit,
            upper_big(not_an_exit),
            "  expect(f(5)).toBe(\"big5\");",
        ),
        (
            "an arm that exits only on a nested condition",
            nested_exit,
            upper_big(nested_exit),
            "  expect(f(5)).toBe(\"big5\");",
        ),
        (
            "a throwing guard the call does not trip",
            throwing,
            upper_big(throwing),
            "  expect(f(50)).toBe(\"big50\");",
        ),
        (
            "the second guard is entered",
            TWO_EXITS,
            upper_big(TWO_EXITS),
            "  expect(f(50, 1)).toBe(\"big50\");",
        ),
        (
            "both exits are passed",
            TWO_EXITS,
            TWO_EXITS.replace("none", "NONE"),
            "  expect(f(50, 0)).toBe(\"none\");",
        ),
        (
            "text comparison, the call passes the guard",
            TEXT_GUARD,
            TEXT_GUARD.replace('!', "?"),
            "  expect(f(\"b\")).toBe(\"b!\");",
        ),
        (
            "a hoisted function on the changed line runs before the exit",
            hoisted,
            upper_big(hoisted),
            "  expect(f(5)).toBe(\"big\");",
        ),
    ] {
        assert_eq!(class(before, &after, body)?, "exposed", "{name}");
    }
    Ok(())
}
