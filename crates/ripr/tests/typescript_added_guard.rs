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

/// One row: a label, the owner's file as the body of a diff (`+` added, `-`
/// removed, a space for the rest), and the test file after `> `. A row without
/// a test uses `DATA`, one without an owner `OWNER`. A blank line ends a row.
struct Row {
    label: &'static str,
    owner: Vec<&'static str>,
    test: String,
}

fn rows(table: &'static str) -> Vec<Row> {
    let read = |row: &'static str| {
        let (label, rest) = row.split_once('\n').unwrap_or((row, ""));
        let (test, owner): (Vec<_>, Vec<_>) = rest.lines().partition(|line| line.starts_with("> "));
        let test: Vec<_> = test.iter().filter_map(|line| line.get(2..)).collect();
        Row {
            label,
            owner: if owner.is_empty() {
                OWNER.lines().collect()
            } else {
                owner
            },
            test: if test.is_empty() {
                DATA.to_string()
            } else {
                test.join("\n")
            },
        }
    };
    table.trim().split("\n\n").map(read).collect()
}

const OWNER: &str = r#" export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   return p + s;
 }"#;

const DATA: &str = r#"test("d", () => { expect(f("data:x", "https://")).toBe("data:x"); });"#;

/// The test fails on the old code and passes on the new code.
const NOTICED: &str = r#"
a prefix the asserted value lacks
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) {
+    return s;
+  }
   return p + s;
 }

a regular expression in the old body
 export function f(s: string, p: string) {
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
 }

a suffix the asserted value lacks
 export function f(s: string) {
+  if (s.startsWith("data:")) return s;
   return s.trim() + '/';
 }
> test("d", () => { expect(f("data:x")).toBe("data:x"); });

a template prefix
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   return `${p}${s}`;
 }

a constant local
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   const out = p + s;
   return out;
 }

null beside a string
 export function f(s: string) {
+  if (s.endsWith('/')) return null;
   return s.trim();
 }
> test("d", () => { expect(f("a/")).toBe(null); });

undefined beside a string
 export function f(s: string) {
+  if (s.includes('/')) return;
   return s + '!';
 }
> test("d", () => { expect(f("a/b")).toBe(undefined); });

a length is never negative
 export function f(s: string) {
+  if (s.startsWith('data:')) return -1;
   return s.length;
 }
> test("d", () => { expect(f("data:x")).toBe(-1); });

a negated test
 export function f(s: string) {
+  if (!s.startsWith('/')) return s;
   return s + '/';
 }
> test("d", () => { expect(f("a")).toBe("a"); });

an empty argument
 export function f(s: string) {
+  if (!s) return s;
   return s + '/';
 }
> test("d", () => { expect(f("")).toBe(""); });

a module constant
 const DATA = 'data:';
 export function f(s: string, p: string) {
+  if (s.startsWith(DATA)) return s;
   return p + s;
 }

a default parameter
 export function f(s: string, p = 'https://') {
+  if (s.startsWith("data:")) return s;
   return p + s;
 }
> test("d", () => { expect(f("data:x")).toBe("data:x"); });

a guard before it that does not hold
 export function f(s: string, p: string) {
   if (s === '') return '';
+  if (s.startsWith("data:")) return s;
   return p + s;
 }

a parameter written after the guard
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   s = s.slice(1);
   return p + s;
 }

an arrow function
 export const f = (s: string, p: string) => {
+  if (s.startsWith('data:')) return s;
   return p + s;
 };

a table row
> test.each([["data:x", "https://", "data:x"]])("t", (a, b, c) => { expect(f(a, b)).toBe(c); });

a local that holds the result
> test("d", () => { const out = f("data:x", "https://"); expect(out).toBe("data:x"); });

an unrelated prototype call
 export function f(s: string, p: string) {
   void Object.prototype.hasOwnProperty.call({}, s);
+  if (s.startsWith("data:")) return s;
   return p + s;
 }

constants in the test
> test("d", () => { const u = "data:x"; const base = "https://"; expect(f(u, base)).toBe(u); });

a length test before the guard
 export function f(s: string, p: string) {
   if (s.length === 0) return s;
+  if (s.startsWith("data:")) return s;
   return p + s;
 }

a returned assertion
> test("d", () => { return expect(f("data:x", "https://")).toBe("data:x"); });

a guard in the place of the only return
 export function f(s: string) {
-  return s.trim();
+  if (s.startsWith("data:")) return s;
 }
> test("d", () => { expect(f("data:x ")).toBe("data:x "); });
"#;

/// The test passes on both versions, fails on both, would still pass with the
/// guard deleted, or states no exact value.
const NOT_SHOWN: &str = r#"
no input enters the guard
> test("d", () => { expect(f("x", "https://")).toBe("https://x"); });

the old code returns the same
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   return s;
 }

one old exit returns the same
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   if (/x/.test(s)) return s;
   return p + s;
 }

an empty prefix
> test("d", () => { expect(f("data:x", "")).toBe("data:x"); });

a prefix the asserted value has
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   return p + s.slice(5);
 }
> test("d", () => { expect(f("data:x", "data:")).toBe("data:x"); });

neither version gives the value
> test("d", () => { expect(f("data:x", "https://")).toBe("other"); });

a prefix parameter assigned before the return
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   p = '';
   return p + s;
 }

a prefix parameter destructured before the return
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   [p] = [''];
   return p + s;
 }

a prefix parameter shorthand before the return
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   ({ p } = { p: '' });
   return p + s;
 }

a prefix parameter cast before the return
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   (p as any) = '';
   return p + s;
 }

a prefix parameter nested before the return
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   const clear = () => { p = ''; };
   clear();
   return p + s;
 }

a prefix shadowed in a block
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   { const p = ''; return p + s; }
 }

an earlier guard returns first
 export function f(s: string, p: string) {
   if (s.includes(":")) return s;
+  if (s.startsWith("data:")) return s;
   return p + s;
 }

an earlier guard ripr cannot decide
 export function f(s: string, p: string) {
   if (/^data/.test(s)) return s;
+  if (s.startsWith("data:")) return s;
   return p + s;
 }

an earlier guard throws
 export function f(s: string, p: string) {
   if (/:/.test(s)) throw new Error('q');
+  if (s.startsWith("data:")) return s;
   return p + s;
 }

a match may be null
 export function f(s: string) {
+  if (s.startsWith('data:')) return null;
   return s.match(/zz/);
 }
> test("d", () => { expect(f("data:x")).toBe(null); });

the old end of the body gives undefined
 export function f(s: string) {
+  if (s.startsWith('data:')) return;
   if (/q/.test(s)) return s + '!';
 }
> test("d", () => { expect(f("data:x")).toBe(undefined); });

a comparison may be true
 export function f(s: string) {
+  if (s.startsWith('data:')) return true;
   return s.length > 2;
 }
> test("d", () => { expect(f("data:x")).toBe(true); });

an object may hold an empty prefix
 export function f(s: string, o: any) {
+  if (s.startsWith("data:")) return s;
   return o.p + s;
 }
> test("d", () => { expect(f("data:x", { p: "" })).toBe("data:x"); });

a fallback is one of its operands
 export function f(s: string, p?: string) {
+  if (s.startsWith("data:")) return s;
   return p || s;
 }
> test("d", () => { expect(f("data:x")).toBe("data:x"); });

a finally block returns the value
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   try { return p + s; } finally { if (/x/.test(s)) return s; }
 }

a switch case returns the value
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   switch (s.length) { case 6: return s; default: return p + s; }
 }

a loop returns the value
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   for (const c of s) { if (c === 'x') return s; }
   return p + s;
 }

a labeled break reaches the value
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   a: { if (/x/.test(s)) break a; return p + s; }
   return s;
 }

the guard only moved
 export function f(s: string, p: string) {
+  if (s.startsWith('data:')) return s;
   void p;
-  if (s.startsWith("data:")) return s;
   return p + s;
 }

the rest changed to the same value
 export function f(s: string, p: string) {
+  if (s.startsWith('data:')) return s;
   void p;
-  return p + s;
+  return s;
 }

the module exports another function
 function g(s: string, p: string) { return s; }
-function f(s: string, p: string) {
+export function f(s: string, p: string) {
+  if (s.startsWith('data:')) return s;
   return p + s;
 }
-void f;
-export { g as f };
+void g;

a negated matcher
> test("d", () => { expect(f("data:x", "https://")).not.toBe("https://data:x"); });

a wrapped result
> test("d", () => { expect(f("data:x", "https://").slice(-6)).toBe("data:x"); });

an assertion under a condition beside another
> test("d", () => { if (1 > 2) { expect(f("data:x", "https://")).toBe("data:x"); } expect(1).toBe(1); });

an assertion after an early return
> test("d", () => { if (Date.now() > 0) return; expect(f("data:x", "https://")).toBe("data:x"); });

a caught assertion
> test("d", () => { try { expect(f("data:x", "https://")).toBe("data:x"); } catch {} });

a constant that is another name in a block
> test("d", () => { const u = "data:x"; const p = "https://"; { const p = ""; expect(f(u, p)).toBe(u); } });

a length test that ends the call
 export function f(s: string, p: string) {
   if (s.length > 2) return s;
+  if (s.startsWith("data:")) return s;
   return p + s;
 }

a function the module replaces
 if (true) { f = (s) => s; }
 export function f(s: string, p: string) {
+  if (s.startsWith("data:")) return s;
   return p + s;
 }

a name `undefined` that holds a value
 export function f(s: string, p = "https://") {
+  if (s.startsWith("data:")) return s;
   return p + s;
 }
> test("d", () => { const undefined = ""; expect(f("data:x", undefined)).toBe("data:x"); });

a replaced string method the change removes
-String.prototype.trim = function () { return String(this); };
 export function f(s: string) {
+  if (s.startsWith("data:")) return s;
   return s.trim();
 }
> test("d", () => { expect(f("data:x ")).toBe("data:x "); });
"#;

/// The runner makes no test, or the test leaves before its assertion.
const NEVER_ASSERTS: &str = r#"
an empty table in a variable
> const rows: string[] = []; test.each(rows)("d", () => { expect(f("data:x", "https://")).toBe("data:x"); });

a test that skips itself
> test("d", (c) => { c["skip"](); expect(f("data:x", "https://")).toBe("data:x"); });

a test that skips itself through a parameter
> test("d", ({ skip: leave }) => { leave(); expect(f("data:x", "https://")).toBe("data:x"); });
"#;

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
    for (index, Row { owner, test, .. }) in rows.iter().enumerate() {
        let side = |other: char| -> Vec<&str> {
            owner
                .iter()
                .copied()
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
            "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -1,{} +1,{} @@\n{}\n",
            old.len(),
            new.len(),
            owner.join("\n")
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
        .map(|(index, Row { label, .. })| {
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
                .ok_or_else(|| format!("{label}: no finding on the guard"))
        })
        .collect()
}

fn assert_class(
    label: &str,
    table: &'static str,
    count: usize,
    expected: &[&str],
) -> Result<(), String> {
    let rows = rows(table);
    assert_eq!(rows.len(), count);
    let classes = guard_classes(label, &rows)?;
    let wrong: Vec<String> = rows
        .iter()
        .zip(&classes)
        .filter(|(_, class)| !expected.contains(&class.as_str()))
        .map(|(row, class)| format!("{}: {class}", row.label))
        .collect();
    assert!(
        wrong.is_empty(),
        "expected {expected:?}:\n{}",
        wrong.join("\n")
    );
    Ok(())
}

#[test]
fn an_exact_test_of_an_added_guard_is_credited() -> Result<(), String> {
    assert_class("noticed", NOTICED, 22, &["exposed"])
}

#[test]
fn a_test_the_old_code_could_pass_does_not_credit_an_added_guard() -> Result<(), String> {
    assert_class("not-shown", NOT_SHOWN, 37, &["weakly_exposed"])
}

#[test]
fn a_test_that_never_asserts_does_not_credit_an_added_guard() -> Result<(), String> {
    // ripr may also say that it cannot tell what such a test shows.
    let expected = ["weakly_exposed", "static_unknown"];
    assert_class("never-asserts", NEVER_ASSERTS, 3, &expected)
}
