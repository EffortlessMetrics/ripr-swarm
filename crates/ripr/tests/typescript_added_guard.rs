//! A guard the change adds (#12459).
//!
//! `if (s.startsWith("data:")) { return s; }` compares nothing at a boundary.
//! An exact assertion notices it when the call enters the guard and no exit of
//! the function before the change gives the asserted value. Every credited row
//! below fails on the old code and passes on the new code under a real test
//! run, and every row whose test passes on both versions stays weak. The rows
//! share one workspace and one `ripr check`, the production path.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::path::{Path, PathBuf};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A label, the owner's file as the body of a diff (`+` added, `-` removed,
/// a space for the rest), and the body of the test file.
type Row = (&'static str, &'static str, &'static str);

const DATA: &str = r#"test("d", () => { expect(f("data:x", "https://")).toBe("data:x"); });"#;

/// The test fails on the old code and passes on the new code.
const NOTICED: &[Row] = &[
    (
        "a prefix the asserted value lacks",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        DATA,
    ),
    (
        "a regular expression in the old body",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   let match = s.match(/^[a-z]{2,}:/);
   if (!match) {
     match = s.match(/^x/);
   }
   if (!match) {
     return p + s;
   }
   return p + s.slice(match[0].length);
 }"#,
        DATA,
    ),
    (
        "a suffix the asserted value lacks",
        r#" export function f(s: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return s.trim() + '/';
 }"#,
        r#"test("d", () => { expect(f("data:x")).toBe("data:x"); });"#,
    ),
    (
        "a template prefix",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return `${p}${s}`;
 }"#,
        DATA,
    ),
    (
        "a constant local",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   const out = p + s;
   return out;
 }"#,
        DATA,
    ),
    (
        "null beside a string",
        r#" export function f(s: string) {
+  if (s.endsWith('/')) return null;
   return s.trim();
 }"#,
        r#"test("d", () => { expect(f("a/")).toBe(null); });"#,
    ),
    (
        "undefined beside a string",
        r#" export function f(s: string) {
+  if (s.includes('/')) return;
   return s + '!';
 }"#,
        r#"test("d", () => { expect(f("a/b")).toBe(undefined); });"#,
    ),
    (
        "a length is never negative",
        r#" export function f(s: string) {
+  if (s.startsWith('data:')) return -1;
   return s.length;
 }"#,
        r#"test("d", () => { expect(f("data:x")).toBe(-1); });"#,
    ),
    (
        "a negated test",
        r#" export function f(s: string) {
+  if (!s.startsWith('/')) return s;
   return s + '/';
 }"#,
        r#"test("d", () => { expect(f("a")).toBe("a"); });"#,
    ),
    (
        "an empty argument",
        r#" export function f(s: string) {
+  if (!s) return s;
   return s + '/';
 }"#,
        r#"test("d", () => { expect(f("")).toBe(""); });"#,
    ),
    (
        "a module constant",
        r#" const DATA = 'data:';
 export function f(s: string, p: string) {
+  if (s.startsWith(DATA)) return s;
   return p + s;
 }"#,
        DATA,
    ),
    (
        "a default parameter",
        r#" export function f(s: string, p = 'https://') {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        r#"test("d", () => { expect(f("data:x")).toBe("data:x"); });"#,
    ),
    (
        "a guard before it that does not hold",
        r#" export function f(s: string, p: string) {
   if (s === '') return '';
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        DATA,
    ),
    (
        "a parameter written after the guard",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   s = s.slice(1);
   return p + s;
 }"#,
        DATA,
    ),
    (
        "an arrow function",
        r#" export const f = (s: string, p: string) => {
+  if (s.startsWith('data:')) return s;
   return p + s;
 };"#,
        DATA,
    ),
    (
        "a table row",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        r#"test.each([["data:x", "https://", "data:x"]])("t", (a, b, c) => { expect(f(a, b)).toBe(c); });"#,
    ),
    (
        "a local that holds the result",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        r#"test("d", () => { const out = f("data:x", "https://"); expect(out).toBe("data:x"); });"#,
    ),
    (
        "an unrelated prototype call",
        r#" export function f(s: string, p: string) {
   void Object.prototype.hasOwnProperty.call({}, s);
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        DATA,
    ),
    (
        "constants in the test",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   return p + s;
 }"#,
        r#"test("d", () => { const u = "data:x"; const base = "https://"; expect(f(u, base)).toBe(u); });"#,
    ),
    (
        "a length test before the guard",
        r#" export function f(s: string, p: string) {
   if (s.length === 0) return s;
+  if (s.startsWith("data:")) return s;
   return p + s;
 }"#,
        DATA,
    ),
];

/// The test passes on both versions, fails on both, would still pass with the
/// guard deleted, or states no exact value.
const NOT_SHOWN: &[Row] = &[
    (
        "no input enters the guard",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        r#"test("d", () => { expect(f("x", "https://")).toBe("https://x"); });"#,
    ),
    (
        "the old code returns the same",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return s;
 }"#,
        DATA,
    ),
    (
        "one old exit returns the same",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   if (/x/.test(s)) return s;
   return p + s;
 }"#,
        DATA,
    ),
    (
        "an empty prefix",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        r#"test("d", () => { expect(f("data:x", "")).toBe("data:x"); });"#,
    ),
    (
        "a prefix the asserted value has",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s.slice(5);
 }"#,
        r#"test("d", () => { expect(f("data:x", "data:")).toBe("data:x"); });"#,
    ),
    (
        "neither version gives the value",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        r#"test("d", () => { expect(f("data:x", "https://")).toBe("other"); });"#,
    ),
    (
        "a prefix parameter assigned before the return",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   p = '';
   return p + s;
 }"#,
        DATA,
    ),
    (
        "a prefix parameter destructured before the return",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   [p] = [''];
   return p + s;
 }"#,
        DATA,
    ),
    (
        "a prefix parameter shorthand before the return",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   ({ p } = { p: '' });
   return p + s;
 }"#,
        DATA,
    ),
    (
        "a prefix parameter loop before the return",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   for (p of ['']) {}
   return p + s;
 }"#,
        DATA,
    ),
    (
        "a prefix parameter cast before the return",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   (p as any) = '';
   return p + s;
 }"#,
        DATA,
    ),
    (
        "a prefix parameter nested before the return",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   const clear = () => { p = ''; };
   clear();
   return p + s;
 }"#,
        DATA,
    ),
    (
        "a prefix shadowed in a block",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   { const p = ''; return p + s; }
 }"#,
        DATA,
    ),
    (
        "an earlier guard returns first",
        r#" export function f(s: string, p: string) {
   if (s.length > 2) return s;
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        DATA,
    ),
    (
        "an earlier guard ripr cannot decide",
        r#" export function f(s: string, p: string) {
   if (/^data/.test(s)) return s;
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        DATA,
    ),
    (
        "an earlier guard throws",
        r#" export function f(s: string, p: string) {
   if (/:/.test(s)) throw new Error('q');
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        DATA,
    ),
    (
        "a match may be null",
        r#" export function f(s: string) {
+  if (s.startsWith('data:')) return null;
   return s.match(/zz/);
 }"#,
        r#"test("d", () => { expect(f("data:x")).toBe(null); });"#,
    ),
    (
        "the old end of the body gives undefined",
        r#" export function f(s: string) {
+  if (s.startsWith('data:')) return;
   if (/q/.test(s)) return s + '!';
 }"#,
        r#"test("d", () => { expect(f("data:x")).toBe(undefined); });"#,
    ),
    (
        "a comparison may be true",
        r#" export function f(s: string) {
+  if (s.startsWith('data:')) return true;
   return s.length > 2;
 }"#,
        r#"test("d", () => { expect(f("data:x")).toBe(true); });"#,
    ),
    (
        "an object may hold an empty prefix",
        r#" export function f(s: string, o: any) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return o.p + s;
 }"#,
        r#"test("d", () => { expect(f("data:x", { p: "" })).toBe("data:x"); });"#,
    ),
    (
        "a fallback is one of its operands",
        r#" export function f(s: string, p?: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p || s;
 }"#,
        r#"test("d", () => { expect(f("data:x")).toBe("data:x"); });"#,
    ),
    (
        "a finally block returns the value",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   try { return p + s; } finally { if (/x/.test(s)) return s; }
 }"#,
        DATA,
    ),
    (
        "a switch case returns the value",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   switch (s.length) { case 6: return s; default: return p + s; }
 }"#,
        DATA,
    ),
    (
        "a loop returns the value",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   for (const c of s) { if (c === 'x') return s; }
   return p + s;
 }"#,
        DATA,
    ),
    (
        "a labeled break reaches the value",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   a: { if (/x/.test(s)) break a; return p + s; }
   return s;
 }"#,
        DATA,
    ),
    (
        "the guard only moved",
        r#" export function f(s: string, p: string) {

+  if (s.startsWith('data:')) return s;
   void p;
-  if (s.startsWith("data:")) return s;
   return p + s;
 }"#,
        DATA,
    ),
    (
        "the rest changed to the same value",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith('data:')) return s;
   void p;
-  return p + s;
+  return s;
 }"#,
        DATA,
    ),
    (
        "the module exports another function",
        r#" function g(s: string, p: string) { return s; }
-function f(s: string, p: string) {
+export function f(s: string, p: string) {
+  if (s.startsWith('data:')) return s;
   return p + s;
 }
-void f;
-export { g as f };
+void g;"#,
        DATA,
    ),
    (
        "a negated matcher",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        r#"test("d", () => { expect(f("data:x", "https://")).not.toBe("https://data:x"); });"#,
    ),
    (
        "a wrapped result",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        r#"test("d", () => { expect(f("data:x", "https://").slice(-6)).toBe("data:x"); });"#,
    ),
    (
        "an assertion under a condition",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        r#"test("d", () => { if (1 > 2) { expect(f("data:x", "https://")).toBe("data:x"); } });"#,
    ),
    (
        "an assertion under a condition beside another",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        r#"test("d", () => { if (1 > 2) { expect(f("data:x", "https://")).toBe("data:x"); } expect(1).toBe(1); });"#,
    ),
    (
        "an assertion after an early return",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        r#"test("d", () => { if (Date.now() > 0) return; expect(f("data:x", "https://")).toBe("data:x"); });"#,
    ),
    (
        "a caught assertion",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }"#,
        r#"test("d", () => { try { expect(f("data:x", "https://")).toBe("data:x"); } catch {} });"#,
    ),
    (
        "a constant that is another name in a block",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   return p + s;
 }"#,
        r#"test("d", () => { const u = "data:x"; const p = "https://"; { const p = ""; expect(f(u, p)).toBe(u); } });"#,
    ),
    (
        "a length test that ends the call",
        r#" export function f(s: string, p: string) {
   if (s.length > 2) return s;
+  if (s.startsWith("data:")) return s;
   return p + s;
 }"#,
        DATA,
    ),
    (
        "an empty table in a variable",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   return p + s;
 }"#,
        r#"const rows: string[] = []; test.each(rows)("d", () => { expect(f("data:x", "https://")).toBe("data:x"); });"#,
    ),
    (
        "a test that skips itself",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   return p + s;
 }"#,
        r#"test("d", (c) => { c["skip"](); expect(f("data:x", "https://")).toBe("data:x"); });"#,
    ),
    (
        "a function the module replaces",
        r#" if (true) { f = (s) => s; }
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   return p + s;
 }"#,
        DATA,
    ),
    (
        "a test that skips itself through a parameter",
        r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   return p + s;
 }"#,
        r#"test("d", ({ skip: leave }) => { leave(); expect(f("data:x", "https://")).toBe("data:x"); });"#,
    ),
];

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The class of the added guard in each row, in order.
fn guard_classes(label: &str, rows: &[Row]) -> Result<Vec<String>, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-added-guard-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"name":"g","type":"module","devDependencies":{"vitest":"^3.0.0"}}"#,
    )?;
    let mut patch = String::new();
    for (index, (_, owner, test)) in rows.iter().enumerate() {
        let side = |other: char| -> Vec<&str> {
            owner
                .lines()
                .filter(|line| !line.starts_with(other))
                .map(|line| line.get(1..).unwrap_or_default())
                .collect()
        };
        let (old, new) = (side('+'), side('-'));
        let file = format!("src/c{index}.ts");
        write_file(root, &file, &format!("{}\n", new.join("\n")))?;
        write_file(
            root,
            &format!("tests/c{index}.test.ts"),
            &format!(
                "import {{ expect, test }} from \"vitest\";\nimport {{ f }} from \"../src/c{index}\";\n\n{test}\n"
            ),
        )?;
        patch.push_str(&format!(
            "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -1,{} +1,{} @@\n{owner}\n",
            old.len(),
            new.len()
        ));
    }
    write_file(root, "change.diff", &patch)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "ripr check exited with {}: {error}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| "report has no findings".to_string())?;
    rows.iter()
        .enumerate()
        .map(|(index, (name, _, _))| {
            let file = format!("src/c{index}.ts");
            findings
                .iter()
                .find(|finding| {
                    finding["probe"]["file"] == file.as_str()
                        && finding["probe"]["expression"]
                            .as_str()
                            .is_some_and(|text| text.trim_start().starts_with("if ("))
                })
                .and_then(|finding| finding["classification"].as_str())
                .map(str::to_string)
                .ok_or_else(|| format!("{name}: no finding on the guard"))
        })
        .collect()
}

fn assert_class(label: &str, rows: &[Row], expected: &str) -> Result<(), String> {
    let classes = guard_classes(label, rows)?;
    let wrong: Vec<String> = rows
        .iter()
        .zip(&classes)
        .filter(|(_, class)| *class != expected)
        .map(|((name, _, _), class)| format!("{name}: {class}"))
        .collect();
    assert!(
        wrong.is_empty(),
        "expected {expected}:\n{}",
        wrong.join("\n")
    );
    Ok(())
}

#[test]
fn an_exact_test_of_an_added_guard_is_credited() -> Result<(), String> {
    assert_class("noticed", NOTICED, "exposed")
}

#[test]
fn a_test_the_old_code_could_pass_does_not_credit_an_added_guard() -> Result<(), String> {
    assert_class("not-shown", NOT_SHOWN, "weakly_exposed")
}
