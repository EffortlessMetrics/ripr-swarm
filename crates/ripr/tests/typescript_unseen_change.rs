//! An exact assertion on an input for which the old and the changed function
//! return the same value (#18936, #20427, #20428, #20429, #21000, #21212).
//!
//! `expect(f("abc")).toBe(false)` runs the changed `["a", "b", "c"].includes(s)`
//! and still gets the value the old code gave. Such an assertion passes on both
//! versions and earns no exact credit. An input on which the versions differ
//! keeps its credit. Every case runs `ripr check`, the production path.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// One edit of `src/m.ts`: `@@` in `source` stands for `old`, then `new`.
struct Edit {
    source: &'static str,
    old: &'static str,
    new: &'static str,
}

/// The module beside `src/m.ts` that some edits import from.
const NAMES: &str = r#"export const PREFIX = "x-";
export function initial(s: string): string {
  return s.charAt(0).toLowerCase();
}
export let state = "x-";
export function change(to: string) {
  state = to;
}
export const second = (_first: number, value: number) => value;
"#;

/// The class of the one finding on the edited line when `src/m.test.ts` is
/// `test`.
fn class_of(edit: &Edit, test: &str) -> Result<String, String> {
    class_beside(edit, test, &[])
}

/// [`class_of`] in a project that also holds `files`.
fn class_beside(edit: &Edit, test: &str, files: &[(&str, &str)]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-unseen-change-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let line = edit
        .source
        .lines()
        .position(|line| line.contains("@@"))
        .ok_or("the source has no edited line")?;
    let text = edit.source.lines().nth(line).ok_or("no edited line")?;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/m.ts", &edit.source.replace("@@", edit.new))?;
    write_file(root, "src/m.test.ts", test)?;
    write_file(root, "src/names.ts", NAMES)?;
    for (path, text) in files {
        write_file(root, path, text)?;
    }
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -{at} +{at} @@\n-{}\n+{}\n",
            text.replace("@@", edit.old),
            text.replace("@@", edit.new),
            at = line + 1,
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("check output is not JSON ({error})"))?;
    // Fixture construction: one finding, on the edited line, related to the
    // test file.
    let Some([finding]) = report["findings"].as_array().map(Vec::as_slice) else {
        return Err(format!("expected one finding: {report}"));
    };
    if finding["probe"]["line"] != line + 1 || !finding.to_string().contains("src/m.test.ts") {
        return Err(format!("unexpected finding: {finding}"));
    }
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class: {finding}"))
}

/// Every named case reads `expected`.
fn assert_class(cases: &[(&str, &Edit, String)], expected: &str) -> Result<(), String> {
    let misses: Vec<String> = cases
        .iter()
        .filter_map(|(name, edit, test)| match class_of(edit, test) {
            Ok(class) if class == expected => None,
            Ok(class) => Some(format!("{name}: expected {expected}, got {class}")),
            Err(error) => Some(format!("{name}: {error}")),
        })
        .collect();
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}

/// A list gains an element.
const LIST: Edit = Edit {
    source: r#"export function f(s: string) {
  return @@;
}
"#,
    old: r#"["a", "b"].includes(s)"#,
    new: r#"["a", "b", "c"].includes(s)"#,
};

/// A list of prefixes gains one.
const PREFIXES: Edit = Edit {
    source: r#"export function f(s: string) {
  return @@;
}
"#,
    old: r#"["./", "../"].some((p) => s.startsWith(p))"#,
    new: r#"["./", "../", ".../"].some((p) => s.startsWith(p))"#,
};

/// A `replace` after a read of the second argument.
const OTHER_ARGUMENT: Edit = Edit {
    source: r#"export function f(s: string, t: string) {
  return @@;
}
"#,
    old: "t.trim()",
    new: r#"t.trim().replace(/~/g, "X")"#,
};

/// A `replace` of spaces after `trim`.
const TRIMMED: Edit = Edit {
    source: r#"export function f(s: string) {
  return @@;
}
"#,
    old: "s.trim()",
    new: r#"s.trim().replace(/ /g, "_")"#,
};

/// A `replace` after a one-letter slice.
const SLICED: Edit = Edit {
    source: r#"export function f(s: string) {
  return @@;
}
"#,
    old: "s.slice(0, 1)",
    new: r#"s.slice(0, 1).replace(/~/g, "X")"#,
};

/// The list stands behind another operand.
const GUARDED: Edit = Edit {
    source: r#"export function f(s: string, t: string) {
  return @@;
}
"#,
    old: r#"t === "on" && ["a"].includes(s)"#,
    new: r#"t === "on" && ["a", "c"].includes(s)"#,
};

/// A bound of one `&&` operand, in a one-line arrow function.
const ARROW: Edit = Edit {
    source: r#"export const pick = (x: number, enabled: boolean) => @@;
"#,
    old: "x > 5 && enabled",
    new: "x >= 5 && enabled",
};

/// The same with a return type.
const TYPED_ARROW: Edit = Edit {
    source: r#"export const pick = (x: number, enabled: boolean): boolean => @@;
"#,
    old: "x > 5 && enabled",
    new: "x >= 5 && enabled",
};

/// The same with the body on the next line.
const NEXT_LINE: Edit = Edit {
    source: r#"export const pick = (x: number, enabled: boolean) =>
  @@;
"#,
    old: "x > 5 && enabled",
    new: "x >= 5 && enabled",
};

/// The `||` twin.
const OR: Edit = Edit {
    source: r#"export const pick = (x: number, enabled: boolean) => @@;
"#,
    old: "x > 5 || enabled",
    new: "x >= 5 || enabled",
};

/// A function on one line.
const ONE_LINE: Edit = Edit {
    source: r#"export function pick(x: number, enabled: boolean) { return @@; }
"#,
    old: "x > 5 && enabled",
    new: "x >= 5 && enabled",
};

/// An option default read with `??`.
const NULLISH: Edit = Edit {
    source: r#"export function slugify(s: string, opts: { sep?: string; lower?: boolean } = {}) {
  const lower = opts.lower ?? @@;
  return lower ? s.toLowerCase() : s;
}
"#,
    old: "true",
    new: "false",
};

/// A default in a destructured parameter.
const DESTRUCTURED: Edit = Edit {
    source: r#"export function slugify(s: string, { lower = @@ }: { lower?: boolean } = {}) {
  return lower ? s.toLowerCase() : s;
}
"#,
    old: "true",
    new: "false",
};

/// A parameter default.
const PARAMETER: Edit = Edit {
    source: r#"export function slugify(s: string, lower = @@) {
  return lower ? s.toLowerCase() : s;
}
"#,
    old: "true",
    new: "false",
};

/// A default value for a missing argument.
const FALLBACK: Edit = Edit {
    source: r#"export function f(a?: number) {
  return @@;
}
"#,
    old: "a ?? 7",
    new: "a ?? 8",
};

/// A test of two conditions replaced by `true`.
const ALWAYS_TRUE: Edit = Edit {
    source: r#"export function f(s: string) {
  return @@;
}
"#,
    old: "/^x/.test(s) && s.length > 1",
    new: "true",
};

/// A separator that only a second `?` shows.
const JOIN: Edit = Edit {
    source: r#"export function f(input: string) {
  const [s0, ...s] = input.split("?");
  return (s0 || "/") + (s.length > 0 ? `?${@@}` : "");
}
"#,
    old: r#"s.join("?")"#,
    new: r#"s.join("")"#,
};

/// `*` replaced by `**`.
const POWER: Edit = Edit {
    source: r#"export function f(n: number) {
  return @@;
}
"#,
    old: "n * 2",
    new: "n ** 2",
};

/// A bound in a loop that builds a list.
const LOOP: Edit = Edit {
    source: r#"export function f(xs: number[]) {
  const out: number[] = [];
  for (const x of xs) {
    if (@@) out.push(x);
  }
  return out;
}
"#,
    old: "x > 1",
    new: "x > 2",
};

/// `src/g.ts`, which imports the changed function.
macro_rules! g_ts {
    ($body:literal) => {
        ("src/g.ts", concat!("import { f } from \"./m\";\n", $body))
    };
}

/// `src/g.test.ts`, which imports the caller.
macro_rules! g_test {
    ($body:literal) => {
        (
            "src/g.test.ts",
            concat!(
                "import { expect, it, vi } from \"vitest\";\nimport { g } from \"./g\";\n",
                $body
            ),
        )
    };
}

/// A module whose function calls the changed one.
const CALLER: (&str, &str) = g_ts!("export function g(n: number) { return f(n) + 1; }\n");

/// A test that runs the caller and checks nothing.
const BARE_RUN: (&str, &str) = g_test!("it(\"b\", () => {\n  g(3);\n});\n");

/// A component that calls the function.
const COMPONENT: (&str, &str) = (
    "src/G.vue",
    "<script setup lang=\"ts\">\nimport { f } from \"./m\";\nconst v = f(3) + 1;\n</script>\n<template><p>{{ v }}</p></template>\n",
);

/// The same, handing the value on as it is.
const PLAIN_CALLER: (&str, &str) = g_ts!("export function g(n: number) { return f(n); }\n");

/// A test that checks the caller where the versions differ.
const CALLER_TEST: (&str, &str) = g_test!("it(\"b\", () => { expect(g(3)).toBe(7); });\n");

/// The module of the function also calls it through another module.
const CYCLE: Edit = Edit {
    source: "import { g } from \"./g\";\nexport function f(n: number) { return @@; }\nexport function k(n: number) { return g(n); }\n",
    ..FACTOR
};

/// The same edit on a line of its own.
const BLOCK: Edit = Edit {
    source: "export function f(n: number) {\n  return @@;\n}\n",
    ..FACTOR
};

/// A rewrite with the same result.
const REWRITE: Edit = Edit {
    source: r#"export function f(n: number) {
  return @@;
}
"#,
    old: "n + n",
    new: "n * 2",
};

/// A bound inside a callback of `replace`.
const CALLBACK: Edit = Edit {
    source: r#"export function f(s: string): string {
  return s.replace(/[a-z]+/g, (m, offset, all) => {
    const last = m.length + offset @@ all.length;
    return last ? m.toUpperCase() : m;
  });
}
"#,
    old: ">=",
    new: ">",
};

/// A bound inside a callback of `filter`.
const FILTER: Edit = Edit {
    source: r#"export function f(xs: number[]) {
  return xs.filter((x) => {
    const big = x @@ 10;
    return big;
  });
}
"#,
    old: ">=",
    new: ">",
};

/// A `slice` bound.
const SLICE_BOUND: Edit = Edit {
    source: r#"export function f(xs: any[]) {
  return @@;
}
"#,
    old: "xs.slice(0, 3)",
    new: "xs.slice(0, 2)",
};

/// The last item replaced by the first.
const LAST_ITEM: Edit = Edit {
    source: r#"export function f(xs: any[]) {
  return @@;
}
"#,
    old: "xs[xs.length - 1]",
    new: "xs[0]",
};

/// A `split` gains a limit.
const SPLIT_LIMIT: Edit = Edit {
    source: r#"export function f(s: string) {
  return @@;
}
"#,
    old: "s.split(',')",
    new: "s.split(',', 2)",
};

/// Another `parseInt` radix.
const RADIX: Edit = Edit {
    source: r#"export function f(s: string) {
  return @@;
}
"#,
    old: "parseInt(s, 10)",
    new: "parseInt(s, 16)",
};

/// A `flat` depth.
const DEPTH: Edit = Edit {
    source: r#"export function f(xs: any[]) {
  return @@;
}
"#,
    old: "xs.flat(2)",
    new: "xs.flat(1)",
};

/// A dropped `sort` of the keys.
const KEY_ORDER: Edit = Edit {
    source: r#"export function f(o: any) {
  return @@;
}
"#,
    old: "Object.keys(o).sort()",
    new: "Object.keys(o)",
};

/// Two spreads trade places.
const SPREADS: Edit = Edit {
    source: r#"export function f(a: any, b: any) {
  return @@;
}
"#,
    old: "{ ...a, ...b }",
    new: "{ ...b, ...a }",
};

/// A loop body behind a bound on another line.
const LOOP_BODY: Edit = Edit {
    source: r#"export function f(n: number): number {
  let r = 0;
  while (n > 10) {
    n -= 10;
    r += @@;
  }
  return r;
}
"#,
    old: "1",
    new: "2",
};

/// A cut at a limit the file names.
const NAMED_LIMIT: Edit = Edit {
    source: r#"const N = 100;
export function f(s: string): string {
  return @@;
}
"#,
    old: "s",
    new: "s.slice(0, N)",
};

/// Two numbers joined another way.
const SUM: Edit = Edit {
    source: r#"export function f(a: number, b: number) {
  return @@;
}
"#,
    old: "a + b",
    new: "a - b",
};

/// A constant of another module decides.
const IMPORTED_CONSTANT: Edit = Edit {
    source: r#"import { PREFIX } from "./names";
export function f(s: string): boolean {
  return @@;
}
"#,
    old: "s.startsWith(PREFIX)",
    new: "s.includes(PREFIX)",
};

/// A function of another module decides.
const IMPORTED_FUNCTION: Edit = Edit {
    source: r#"import * as names from "./names";
export function f(s: string): boolean {
  return names.initial(s) @@;
}
"#,
    old: r#"=== "a""#,
    new: r#"<= "a""#,
};

/// A binding that the other module writes to.
const IMPORTED_STATE: Edit = Edit {
    source: r#"import { state } from "./names";
export function f(s: string): boolean {
  return @@;
}
"#,
    old: "s.startsWith(state)",
    new: "s.includes(state)",
};

/// A pattern takes one dash instead of all.
const DASHES: Edit = Edit {
    source: r#"export function f(s: string): string {
  return s.replace(@@, "");
}
"#,
    old: "/-+$/",
    new: "/-$/",
};

/// A captured part, read by its place.
const CAPTURED: Edit = Edit {
    source: r#"export function f(s: string): string {
  const [, name = "", value = ""] = s.match(@@) || [];
  return name + ":" + value;
}
"#,
    old: r"/^(\w+)=(\w*)/",
    new: r"/^(\w+)=?(\w*)/",
};

/// A Vitest file with `rest` below its imports.
const DEDUPED: Edit = Edit {
    source: r#"export function f(list: number[]): number[] {
  return @@;
}
"#,
    old: "[...new Set(list)]",
    new: "list.slice()",
};

const CLASS_NAME: Edit = Edit {
    source: r#"export function f(value: unknown): boolean {
  return @@;
}
"#,
    old: "Object.prototype.toString.call(value) === \"[object Date]\" && value instanceof Date",
    new: "value instanceof Date",
};

fn file(rest: &str) -> String {
    format!("import {{ expect, it }} from \"vitest\";\n{rest}")
}

/// #20427: the new text stands in the test, not in an input that activates it.
#[test]
fn a_new_alternative_no_input_activates_earns_no_exact_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "an input that only contains the element",
                &LIST,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('abc')).toBe(false); });
"#,
                ),
            ),
            (
                "an input with the prefix inside",
                &PREFIXES,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('a.../x')).toBe(false); });
"#,
                ),
            ),
            (
                "the needle in another argument",
                &OTHER_ARGUMENT,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('a~b', 'c')).toBe('c'); });
"#,
                ),
            ),
            (
                "the needle trimmed away",
                &TRIMMED,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f(' a ')).toBe('a'); });
"#,
                ),
            ),
            (
                "the needle sliced away",
                &SLICED,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('a~b')).toBe('a'); });
"#,
                ),
            ),
            (
                "the text in an unrelated literal",
                &PREFIXES,
                file(
                    r#"import { f } from "./m";
it("c", () => { const other = '.../x'; expect(other.length).toBe(5); expect(f('./a')).toBe(true); });
"#,
                ),
            ),
            (
                "a false operand",
                &GUARDED,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('c', 'off')).toBe(false); });
"#,
                ),
            ),
            (
                "an input and a result in locals",
                &LIST,
                file(
                    r#"import { f } from "./m";
it("c", () => { const input = 'abc'; const got = f(input); expect(got).toBe(false); });
"#,
                ),
            ),
            (
                "a table",
                &LIST,
                file(
                    r#"import { f } from "./m";
it.each([["abc", false], ["a", true]])("%s", (input, want) => {
  expect(f(input)).toBe(want);
});
"#,
                ),
            ),
            (
                "a weaker check of the same call",
                &LIST,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('abc')).toBe(false); expect(f('abc')).toBeDefined(); });
"#,
                ),
            ),
        ],
        "weakly_exposed",
    )
}

/// Controls of #20427.
#[test]
fn a_new_alternative_an_input_activates_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "the element",
                &LIST,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('c')).toBe(true); });
"#,
                ),
            ),
            (
                "the prefix",
                &PREFIXES,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('.../x')).toBe(true); });
"#,
                ),
            ),
            (
                "the needle in the argument",
                &OTHER_ARGUMENT,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('c', 'a~b')).toBe('aXb'); });
"#,
                ),
            ),
            (
                "an inner space",
                &TRIMMED,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f(' a b ')).toBe('a_b'); });
"#,
                ),
            ),
            (
                "the needle first",
                &SLICED,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('~b')).toBe('X'); });
"#,
                ),
            ),
            (
                "the literal as the input",
                &PREFIXES,
                file(
                    r#"import { f } from "./m";
it("c", () => { const other = '.../x'; expect(other.length).toBe(5); expect(f(other)).toBe(true); });
"#,
                ),
            ),
            (
                "a true operand",
                &GUARDED,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('c', 'on')).toBe(true); });
"#,
                ),
            ),
            (
                "a local that holds the element",
                &LIST,
                file(
                    r#"import { f } from "./m";
it("c", () => { const input = 'c'; const got = f(input); expect(got).toBe(true); });
"#,
                ),
            ),
            (
                "a table with the element",
                &LIST,
                file(
                    r#"import { f } from "./m";
it.each([["abc", false], ["c", true]])("%s", (input, want) => {
  expect(f(input)).toBe(want);
});
"#,
                ),
            ),
            (
                "a weaker check that sees the change",
                &LIST,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('abc')).toBe(false); expect(f('c')).toBeTruthy(); });
"#,
                ),
            ),
        ],
        "exposed",
    )
}

/// #20428: the input is the bound and the other operand decides.
#[test]
fn a_boundary_another_clause_decides_earns_no_exact_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "an arrow function",
                &ARROW,
                file(
                    r#"import { pick } from "./m";
it("c", () => { expect(pick(5, false)).toBe(false); });
"#,
                ),
            ),
            (
                "a return type",
                &TYPED_ARROW,
                file(
                    r#"import { pick } from "./m";
it("c", () => { expect(pick(5, false)).toBe(false); });
"#,
                ),
            ),
            (
                "the body on the next line",
                &NEXT_LINE,
                file(
                    r#"import { pick } from "./m";
it("c", () => { expect(pick(5, false)).toBe(false); });
"#,
                ),
            ),
            (
                "an or",
                &OR,
                file(
                    r#"import { pick } from "./m";
it("c", () => { expect(pick(5, true)).toBe(true); });
"#,
                ),
            ),
            (
                "a one-line function",
                &ONE_LINE,
                file(
                    r#"import { pick } from "./m";
it("c", () => { expect(pick(5, false)).toBe(false); });
"#,
                ),
            ),
        ],
        "weakly_exposed",
    )
}

/// Controls of #20428.
#[test]
fn a_boundary_that_decides_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "an arrow function",
                &ARROW,
                file(
                    r#"import { pick } from "./m";
it("c", () => { expect(pick(5, true)).toBe(true); });
"#,
                ),
            ),
            (
                "a return type",
                &TYPED_ARROW,
                file(
                    r#"import { pick } from "./m";
it("c", () => { expect(pick(5, true)).toBe(true); });
"#,
                ),
            ),
            (
                "the body on the next line",
                &NEXT_LINE,
                file(
                    r#"import { pick } from "./m";
it("c", () => { expect(pick(5, true)).toBe(true); });
"#,
                ),
            ),
            (
                "an or",
                &OR,
                file(
                    r#"import { pick } from "./m";
it("c", () => { expect(pick(5, false)).toBe(true); });
"#,
                ),
            ),
            (
                "a one-line function",
                &ONE_LINE,
                file(
                    r#"import { pick } from "./m";
it("c", () => { expect(pick(5, true)).toBe(true); });
"#,
                ),
            ),
            (
                "both inputs",
                &ARROW,
                file(
                    r#"import { pick } from "./m";
it("c", () => { expect(pick(5, false)).toBe(false); expect(pick(5, true)).toBe(true); });
"#,
                ),
            ),
        ],
        "exposed",
    )
}

/// #20429: the omitted option applies and both branches return the input.
#[test]
fn a_default_whose_branches_agree_earns_no_exact_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "an option",
                &NULLISH,
                file(
                    r#"import { slugify } from "./m";
it("c", () => { expect(slugify("abc")).toBe("abc"); });
"#,
                ),
            ),
            (
                "a destructured option",
                &DESTRUCTURED,
                file(
                    r#"import { slugify } from "./m";
it("c", () => { expect(slugify("abc")).toBe("abc"); });
"#,
                ),
            ),
            (
                "a parameter",
                &PARAMETER,
                file(
                    r#"import { slugify } from "./m";
it("c", () => { expect(slugify("abc")).toBe("abc"); });
"#,
                ),
            ),
        ],
        "weakly_exposed",
    )
}

/// The default counts only above a limit that another line holds (#21492).
#[test]
fn a_default_that_counts_above_a_limit_is_asked_about_there() -> Result<(), String> {
    let edit = Edit {
        source: r#"export function price(n: number, opts: { vip?: boolean } = {}) {
  const vip = opts.vip ?? @@;
  return vip ? (n > 100 ? 100 : n) : n;
}
"#,
        old: "false",
        new: "true",
    };
    let test = |n: &str, want: &str| {
        file(&format!(
            "import {{ price }} from \"./m\";\nit(\"c\", () => {{ expect(price({n})).toBe({want}); }});\n"
        ))
    };
    let unseen = [
        ("below", &edit, test("50", "50")),
        ("at", &edit, test("100", "100")),
    ];
    assert_class(&unseen, "weakly_exposed")?;
    assert_class(&[("above", &edit, test("200", "100"))], "exposed")
}

/// Controls of #20429.
#[test]
fn a_default_whose_branches_differ_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "an option",
                &NULLISH,
                file(
                    r#"import { slugify } from "./m";
it("c", () => { expect(slugify("Abc")).toBe("abc"); });
"#,
                ),
            ),
            (
                "a parameter",
                &PARAMETER,
                file(
                    r#"import { slugify } from "./m";
it("c", () => { expect(slugify("Abc")).toBe("abc"); });
"#,
                ),
            ),
        ],
        "exposed",
    )
}

/// #18936: no tested input makes the edit matter.
#[test]
fn inputs_that_cannot_tell_the_versions_apart_earn_no_exact_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "every row expects true",
                &ALWAYS_TRUE,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('xa')).toBe(true); });
"#,
                ),
            ),
            (
                "one question mark",
                &JOIN,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('/a?b=1')).toBe('/a?b=1'); });
"#,
                ),
            ),
            (
                "zero times a factor",
                &FACTOR,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f(0)).toBe(0); });
"#,
                ),
            ),
            (
                "two times two",
                &POWER,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f(2)).toBe(4); });
"#,
                ),
            ),
            (
                "no item between the bounds",
                &LOOP,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f([1, 3])).toEqual([3]); });
"#,
                ),
            ),
            (
                "a fallback no call uses",
                &FALLBACK,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f(3)).toBe(3); });
"#,
                ),
            ),
        ],
        "weakly_exposed",
    )
}

/// The pattern gains a letter; the module gives the function a second name.
const DASHED: Edit = Edit {
    source: "export function f(word: string): string {\n  return word.replace(@@, \"-\");\n}\nexport const h = f;\n",
    old: "/[a-c]/g",
    new: "/[a-d]/g",
};

/// `v <= t` loses its boundary; the module gives the function a second name.
const BELOW: Edit = Edit {
    source: r#"export function f(v: number, t: number) {
  return Boolean(@@);
}
export const h = f;
"#,
    old: "v <= t",
    new: "v < t",
};

/// The boundary is checked under another name of the function.
#[test]
fn a_check_under_another_name_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "a local name",
                &BELOW,
                file(
                    r#"import { f } from "./m";
it("a", () => { expect(f(3, 5)).toBe(true); });
it("b", () => { const g = f; expect(g(5, 5)).toBe(true); });
"#,
                ),
            ),
            (
                "a name of the module",
                &DASHED,
                file(
                    r#"import { f, h } from "./m";
it("a", () => { expect(f("xyz")).toBe("xyz"); });
it("b", () => { expect(h("d")).toBe("d"); });
"#,
                ),
            ),
        ],
        "exposed",
    )?;
    assert_class(
        &[
            (
                "no boundary check",
                &BELOW,
                file(
                    r#"import { f } from "./m";
it("a", () => { expect(f(3, 5)).toBe(true); });
"#,
                ),
            ),
            (
                "no check of the second name",
                &DASHED,
                file(
                    r#"import { f } from "./m";
it("a", () => { expect(f("xyz")).toBe("xyz"); });
"#,
                ),
            ),
        ],
        "weakly_exposed",
    )
}

/// Controls of #18936.
#[test]
fn an_edit_the_tests_can_tell_or_that_changes_nothing_keeps_its_class() -> Result<(), String> {
    assert_class(
        &[
            (
                "a fallback one call uses",
                &FALLBACK,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f(3)).toBe(3);expect(f()).toBe(7); });
"#,
                ),
            ),
            (
                "a row that expects false",
                &ALWAYS_TRUE,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('xa')).toBe(true);expect(f('a')).toBe(false); });
"#,
                ),
            ),
            (
                "two question marks",
                &JOIN,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f('/a?b=1?c')).toBe('/a?b=1?c'); });
"#,
                ),
            ),
            (
                "three times three",
                &POWER,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f(3)).toBe(9); });
"#,
                ),
            ),
            (
                "a rewrite",
                &REWRITE,
                file(
                    r#"import { f } from "./m";
it("c", () => { expect(f(3)).toBe(6); });
"#,
                ),
            ),
        ],
        "exposed",
    )
}

/// #21000: no match reaches the boundary.
#[test]
fn a_boundary_in_a_callback_away_from_the_input_earns_no_exact_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "a callback of replace",
                &CALLBACK,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f("a1")).toBe("a1") });
"#,
                ),
            ),
            (
                "a callback of filter",
                &FILTER,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f([1, 20])).toEqual([20]) });
"#,
                ),
            ),
        ],
        "weakly_exposed",
    )
}

/// Control of #21000.
#[test]
fn a_boundary_in_a_callback_the_input_reaches_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &[(
            "a callback of replace",
            &CALLBACK,
            file(
                r#"import { f } from "./m";
it("t", () => { expect(f("1a")).toBe("1A") });
"#,
            ),
        )],
        "exposed",
    )
}

/// #20844, #20923, #20887, #20812: a longer, deeper or larger input would tell.
#[test]
fn a_short_or_plain_input_that_hides_the_edit_earns_no_exact_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "a list below both bounds",
                &SLICE_BOUND,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f([1])).toEqual([1]); });
"#,
                ),
            ),
            (
                "a list of one item",
                &LAST_ITEM,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f([4])).toBe(4); });
"#,
                ),
            ),
            (
                "fewer parts than the limit",
                &SPLIT_LIMIT,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f('a,b')).toEqual(['a', 'b']); });
"#,
                ),
            ),
            (
                "a digit alike in both radixes",
                &RADIX,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f('7')).toBe(7); });
"#,
                ),
            ),
            (
                "one level of nesting",
                &DEPTH,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f([1, [2]])).toEqual([1, 2]); });
"#,
                ),
            ),
            (
                "keys in order",
                &KEY_ORDER,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f({ a: 1, b: 2 })).toEqual(['a', 'b']); });
"#,
                ),
            ),
            (
                "no shared key",
                &SPREADS,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f({ x: 1 }, { y: 2 })).toEqual({ x: 1, y: 2 }); });
"#,
                ),
            ),
            (
                "a loop not entered",
                &LOOP_BODY,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f(3)).toBe(0); });
"#,
                ),
            ),
            (
                "a text below the limit",
                &NAMED_LIMIT,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f('foo')).toBe('foo'); });
"#,
                ),
            ),
        ],
        "weakly_exposed",
    )
}

/// Controls of the same edits.
#[test]
fn an_input_that_shows_the_edit_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "a shared key",
                &SPREADS,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f({ x: 1 }, { x: 2 })).toEqual({ x: 2 }); });
"#,
                ),
            ),
            (
                "a loop entered once",
                &LOOP_BODY,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f(13)).toBe(1); });
"#,
                ),
            ),
            (
                "a list past the bound",
                &SLICE_BOUND,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f([1, 2, 3])).toEqual([1, 2, 3]); });
"#,
                ),
            ),
            (
                "two items",
                &LAST_ITEM,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f([3, 4])).toBe(4); });
"#,
                ),
            ),
            (
                "two levels of nesting",
                &DEPTH,
                file(
                    r#"import { f } from "./m";
it("t", () => { expect(f([1, [[2]]])).toEqual([1, 2]); });
"#,
                ),
            ),
        ],
        "exposed",
    )
}

/// #18936: the function reads another module, or the test runs over a table.
#[test]
fn inputs_that_hide_an_edit_in_modules_and_tables_earn_no_exact_credit() -> Result<(), String> {
    assert_class(
        &[
            ("a prefix both read", &IMPORTED_CONSTANT, file(PREFIXED)),
            ("a letter both accept", &IMPORTED_FUNCTION, file(LETTER)),
            ("no row ends in two dashes", &DASHES, file(&rows("b-"))),
            ("no `it.each` row does", &DASHES, file(&each("b-"))),
            (
                "a list without a repeated value",
                &DEDUPED,
                file(
                    "import { f } from \"./m\";\nit(\"t\", () => {\n  const list = [2, 1];\n  expect(f(list)).toEqual(list);\n});\n",
                ),
            ),
            (
                "a class the test also names",
                &CLASS_NAME,
                file(
                    "import { f } from \"./m\";\nit(\"t\", () => { expect(f(new Date())).toBe(true); });\nit(\"Date\", () => { expect(typeof Date).toBe(\"function\"); expect(f(\"Date\")).toBe(false); });\n",
                ),
            ),
            (
                "a text with the sign",
                &CAPTURED,
                file(&captured("a=1", "a:1")),
            ),
            (
                "a helper that ignores the result",
                &SUM,
                file(&body("expect(second(r, 3)).toBe(3);")),
            ),
            (
                "an assertion that only its own result lets run",
                &SUM,
                file(&body("if (r === 3) expect(r).toBe(3);")),
            ),
        ],
        "weakly_exposed",
    )
}

/// The same edits on an input that tells, and those the reading must leave.
#[test]
fn inputs_that_show_an_edit_in_modules_and_tables_keep_their_credit() -> Result<(), String> {
    let mocked = format!("vi.mock(\"./names\", () => ({{ PREFIX: \"id\" }}));\n{PREFIXED}")
        .replace(
            "import { f }",
            "import { vi } from \"vitest\";\nimport { f }",
        );
    assert_class(
        &[
            (
                "a list with a repeated value",
                &DEDUPED,
                file(
                    "import { f } from \"./m\";\nit(\"t\", () => {\n  const list = [2, 1];\n  expect(f([2, 1, 2])).toEqual(list);\n});\n",
                ),
            ),
            (
                "an expected list the owner may write to",
                &DEDUPED,
                file(
                    "import { f } from \"./m\";\nit(\"t\", () => {\n  const list = [2, 1, 2];\n  expect(f(list)).toEqual([...new Set(list)]);\n});\n",
                ),
            ),
            (
                "a prefix in the middle",
                &IMPORTED_CONSTANT,
                file(&PREFIXED.replace("x-id", "id-x-").replace("true", "false")),
            ),
            ("a mocked module", &IMPORTED_CONSTANT, file(&mocked)),
            ("a binding that changes", &IMPORTED_STATE, file(PREFIXED)),
            ("a row ends in two dashes", &DASHES, file(&rows("b--"))),
            ("an `it.each` row does", &DASHES, file(&each("b--"))),
            (
                "an assertion the result reaches",
                &SUM,
                file(&body(
                    "if (r === 3) expect(r).toBe(3);\n  else throw new Error();",
                )),
            ),
            (
                "an assertion below a return not taken",
                &SUM,
                file(&body("if (!r) return;\n  expect(r).toBe(3);")),
            ),
        ],
        "exposed",
    )
}

const PREFIXED: &str = r#"import { f } from "./m";
it("t", () => { expect(f("x-id")).toBe(true); });
"#;

const LETTER: &str = r#"import { f } from "./m";
it("t", () => { expect(f("Abc")).toBe(true); });
"#;

fn rows(last: &str) -> String {
    format!(
        "import {{ f }} from \"./m\";\nfor (const text of [\"a\", \"{last}\"]) {{\n  it(text, () => {{ expect(f(text)).toBe(text[0]); }});\n}}\n"
    )
}

fn each(last: &str) -> String {
    format!(
        "import {{ f }} from \"./m\";\nit.each([[\"a\", \"a\"], [\"{last}\", \"b\"]])(\"%s\", (text, want) => {{ expect(f(text)).toBe(want); }});\n"
    )
}

/// A test that calls `f(1, 2)` and goes on with `rest`.
fn body(rest: &str) -> String {
    format!(
        "import {{ f }} from \"./m\";\nimport {{ second }} from \"./names\";\nit(\"t\", () => {{\n  const r = f(1, 2);\n  {rest}\n}});\n"
    )
}

fn captured(text: &str, want: &str) -> String {
    format!(
        "import {{ f }} from \"./m\";\nit(\"t\", () => {{ expect(f(\"{text}\")).toBe(\"{want}\"); }});\n"
    )
}

/// A function with a loop that `x` keeps small and a nearby input does not.
macro_rules! looping {
    ($body:literal) => {
        Edit {
            source: concat!(
                "export function f(x: number, on = true): any {\n  ",
                $body,
                "\n  return x + 1 @@ 1000 && on;\n}\n"
            ),
            old: ">",
            new: ">=",
        }
    };
}

/// The reader runs the function itself, so it must end where the function
/// does not. Such a reading has no answer and the class stays.
#[test]
fn a_loop_the_reader_cannot_finish_keeps_the_class() -> Result<(), String> {
    let doubles =
        looping!("let a: number[] = [1]; for (let i = 0; i < x * 1e6; i++) a = [...a, ...a];");
    let copies = looping!("let a: number[] = []; for (let i = 0; i < x * 1e6; i++) a = [...a, i];");
    let searches = looping!("for (let i = 0; i < x * 1e6; i++) /(a|aa)+$/.test('aaaaaaaaaaaab');");
    let splits = looping!("for (let i = 0; i < x * 1e6; i++) 'abcdefghi'.repeat(200).split('');");
    let nests = looping!("let a: any = []; for (let i = 0; i < x * 1e6; i++) a = [a, a];");
    let calls = looping!("const g = (n: number): number => g(n + x); g(0);");
    let short = looping!("let s = 0; for (let i = 0; i < x; i++) s += i;");
    let test =
        || file("import { f } from \"./m\";\nit(\"t\", () => { expect(f(3)).toBe(false) });\n");
    assert_class(&[("a short loop", &short, test())], "weakly_exposed")?;
    assert_class(
        &[
            ("a list that doubles", &doubles, test()),
            ("a list copied to add to it", &copies, test()),
            ("a slow pattern", &searches, test()),
            ("a long text split", &splits, test()),
            ("a list nested in itself", &nests, test()),
            ("a call that never returns", &calls, test()),
        ],
        "exposed",
    )
}

/// Each round of `for (let ...)` has its own variable, so callbacks made in
/// it give different values.
#[test]
fn a_callback_keeps_the_variable_of_its_round() -> Result<(), String> {
    let edit = Edit {
        source: "export function f(n: number): number[] {\n  const fs: (() => number)[] = [];\n  for (let i = 0; i < n; i++) fs.push(() => i);\n  return fs.map((g) => @@);\n}\n",
        old: "2",
        new: "g()",
    };
    let test = |expected: &str, n: &str| {
        file(&format!(
            "import {{ f }} from \"./m\";\nit(\"t\", () => {{ expect(f({n})).toEqual({expected}) }});\n"
        ))
    };
    assert_class(&[("two rounds", &edit, test("[2, 2]", "2"))], "exposed")?;
    assert_class(&[("no rounds", &edit, test("[]", "0"))], "weakly_exposed")
}

/// A default both branches ignore for the tested input.
const DEFAULT: Edit = Edit {
    source: r#"export function price(n: number, opts: { vip?: boolean } = {}) {
  const vip = opts.vip ?? @@;
  return vip ? (n > 100 ? 100 : n) : n;
}
"#,
    old: "false",
    new: "true",
};

/// A changed factor.
const FACTOR: Edit = Edit {
    source: r#"export function f(n: number) { return @@; }
"#,
    old: "n * 2",
    new: "n * 3",
};

/// #20429: the omitted option applies, and it decides only above 100.
#[test]
fn an_omitted_default_earns_credit_only_where_it_decides() -> Result<(), String> {
    let test = |n: &str, want: &str| {
        file(&format!(
            "import {{ price }} from \"./m\";\nit(\"c\", () => {{ expect(price({n})).toBe({want}); }});\n"
        ))
    };
    assert_class(&[("below", &DEFAULT, test("50", "50"))], "weakly_exposed")?;
    assert_class(&[("above", &DEFAULT, test("200", "100"))], "exposed")
}

/// The reader runs the function itself, so it must end where the function
/// does not. Such a reading has no answer and the class stays.
#[test]
fn a_call_the_reader_cannot_finish_keeps_the_class() -> Result<(), String> {
    let calls = Edit {
        source: "export function f(x: number, on = true): any {\n  const g = (n: number): number => (n < 2 ? n : g(n - 1) + g(n - 2));\n  const y = g(x * 10);\n  return x @@ 1000 && on;\n}\n",
        old: ">",
        new: ">=",
    };
    let test = file("import { f } from \"./m\";\nit(\"t\", () => { expect(f(6)).toBe(false) });\n");
    assert_class(&[("a call that takes too long", &calls, test)], "exposed")
}

/// #21797, #21799, #22003: beside a direct test that cannot tell the versions
/// apart stands one that can, and it reaches the function another way.
#[test]
fn a_test_that_reaches_the_function_another_way_keeps_its_credit() -> Result<(), String> {
    let blind = "it(\"a\", () => { expect(f(0)).toBe(0); });\n";
    let inside = Edit {
        source: "export function f(n: number) { return @@; }\nexport const g = (n: number) => f(n) + 1;\n",
        ..FACTOR
    };
    for (name, edit, tests, files) in [
        (
            "a caller in another module",
            &FACTOR,
            "import { f } from \"./m\";\nimport { g } from \"./g\";\nit(\"b\", () => { expect(g(3)).toBe(7); });\n",
            vec![CALLER],
        ),
        (
            "a caller in the same module",
            &inside,
            "import { f, g } from \"./m\";\nit(\"b\", () => { expect(g(3)).toBe(7); });\n",
            vec![],
        ),
        (
            "a caller in another test file",
            &FACTOR,
            "import { f } from \"./m\";\n",
            vec![CALLER, CALLER_TEST],
        ),
        (
            "a caller whose result an unread check takes",
            &BLOCK,
            "import { f } from \"./m\";\n",
            vec![
                CALLER,
                g_test!(
                    "import { verify } from \"./verify\";\nit(\"b\", () => { verify(g(3), 7); });\n"
                ),
            ],
        ),
        (
            "a module mock that keeps the original",
            &BLOCK,
            "import { f } from \"./m\";\n",
            vec![
                CALLER,
                g_test!(
                    "vi.mock(\"./m\", async (load) => ({ ...(await load<any>()), other: 1 }));\nit(\"b\", () => { expect(g(3)).toBe(7); });\n"
                ),
            ],
        ),
        (
            "a caller that throws",
            &BLOCK,
            "import { f } from \"./m\";\n",
            vec![
                g_ts!(
                    "export function g(n: number) { if (f(n) !== n * 2) throw new Error(\"bad\"); }\n"
                ),
                g_test!("it(\"b\", () => {\n  g(5);\n});\n"),
            ],
        ),
        (
            "a caller that must not throw",
            &BLOCK,
            "import { f } from \"./m\";\n",
            vec![
                CALLER,
                g_test!("it(\"b\", () => { expect(() => {\n  g(5);\n}).not.toThrow(); });\n"),
            ],
        ),
        (
            "a check in a callback of the caller",
            &BLOCK,
            "import { f } from \"./m\";\n",
            vec![
                g_ts!("export function g(n: number, done: any) { done(f(n) + 1); }\n"),
                g_test!("it(\"b\", () => {\n  g(3, (r) => { expect(r).toBe(7); });\n});\n"),
            ],
        ),
        (
            "a mock whose factory calls a helper",
            &BLOCK,
            "import { f } from \"./m\";\n",
            vec![
                CALLER,
                g_test!(
                    "vi.mock(\"./m\", () => real());\nit(\"b\", () => { expect(g(3)).toBe(7); });\n"
                ),
            ],
        ),
        (
            "a caller whose helper throws",
            &BLOCK,
            "import { f } from \"./m\";\n",
            vec![
                g_ts!(
                    "import { limit } from \"./limit\";\nexport function g(n: number) { return limit(f(n)); }\n"
                ),
                BARE_RUN,
                (
                    "src/limit.ts",
                    "export function limit(v: number) { if (v > 6) throw new Error(\"big\"); return v; }\n",
                ),
            ],
        ),
        (
            "a caller that reads a member of a lookup",
            &BLOCK,
            "import { f } from \"./m\";\n",
            vec![
                g_ts!(
                    "const LABELS: any = { 6: \"six\" };\nexport function g(n: number) { return LABELS[f(n)].length; }\n"
                ),
                BARE_RUN,
            ],
        ),
        (
            "a caller with a typed call of its helper",
            &BLOCK,
            "import { f } from \"./m\";\n",
            vec![
                g_ts!(
                    "import { limit } from \"./limit\";\nexport function g(n: number) { return limit<number>(f(n)); }\n"
                ),
                BARE_RUN,
            ],
        ),
        (
            "a caller that takes the value apart",
            &BLOCK,
            "import { f } from \"./m\";\n",
            vec![
                g_ts!("export function g(n: number) { const { a }: any = f(n); return a; }\n"),
                BARE_RUN,
            ],
        ),
        (
            "a path that the test completes",
            &BLOCK,
            "import { f } from \"./m\";\n",
            vec![
                CALLER,
                (
                    "src/g.test.ts",
                    "import { expect, it } from \"vitest\";\nit(\"b\", async () => { const n = \"g\"; const m = await import(`./${n}`); expect(m[n](3)).toBe(7); });\n",
                ),
            ],
        ),
        (
            "a caller in a frozen export",
            &FACTOR,
            "import { f } from \"./m\";\nconst { g } = require(\"./g\");\nit(\"b\", () => { expect(g(3)).toBe(7); });\n",
            vec![(
                "src/g.js",
                "const { f } = require(\"./m\");\nmodule.exports = Object.freeze({ g: (n) => f(n) + 1 });\n",
            )],
        ),
        (
            "a component that calls it",
            &FACTOR,
            "import { f } from \"./m\";\n",
            vec![
                COMPONENT,
                (
                    "src/g.test.ts",
                    "import { expect, it } from \"vitest\";\nimport G from \"./G.vue\";\nit(\"b\", () => { expect(mount(G).text()).toBe(\"7\"); });\n",
                ),
            ],
        ),
        (
            "a component loaded behind a bundler comment",
            &FACTOR,
            "import { f } from \"./m\";\n",
            vec![
                COMPONENT,
                (
                    "src/g.test.ts",
                    "import { expect, it } from \"vitest\";\nit(\"b\", async () => { const G = await import(/* webpackChunkName: \"g\" */ \"./G.vue\"); expect(mount(G).text()).toBe(\"7\"); });\n",
                ),
            ],
        ),
        (
            "a component loaded past its mock",
            &FACTOR,
            "import { f } from \"./m\";\n",
            vec![
                COMPONENT,
                (
                    "src/g.test.ts",
                    "import { expect, it, vi } from \"vitest\";\nit(\"b\", async () => { const G = await vi.importActual<any>(\"./G.vue\"); expect(mount(G).text()).toBe(\"7\"); });\n",
                ),
            ],
        ),
        (
            "a word for skipping that the file gives another meaning",
            &FACTOR,
            "import { f } from \"./m\";\n",
            vec![
                CALLER,
                g_test!("const xit = it;\nxit(\"b\", () => { expect(g(3)).toBe(7); });\n"),
            ],
        ),
        (
            "a word for skipping that a helper gives",
            &FACTOR,
            "import { f } from \"./m\";\n",
            vec![
                CALLER,
                (
                    "src/g.test.ts",
                    "import { expect } from \"vitest\";\nimport { xit } from \"./helpers\";\nimport { g } from \"./g\";\nxit(\"b\", () => { expect(g(3)).toBe(7); });\n",
                ),
            ],
        ),
        (
            "a runner that a helper gives",
            &FACTOR,
            "import { f } from \"./m\";\n",
            vec![
                CALLER,
                (
                    "src/g.test.ts",
                    "import { expect } from \"vitest\";\nimport { it } from \"@/helpers\";\nimport { g } from \"./g\";\nit.skip(\"b\", () => { expect(g(3)).toBe(7); });\n",
                ),
            ],
        ),
        (
            "a caller that loads a file by the value",
            &BLOCK,
            "import { f } from \"./m\";\n",
            vec![
                g_ts!("export function g(n: number) { return require(\"./data/\" + f(n)); }\n"),
                BARE_RUN,
            ],
        ),
        (
            "a test beside a skipped one",
            &FACTOR,
            "import { f } from \"./m\";\n",
            vec![
                CALLER,
                (
                    "src/g.test.ts",
                    "import { expect, it } from \"vitest\";\nit.skip(\"a\", () => { check(1); });\nimport type { H } from \"./h\";\nit(\"b\", async () => {\n  if (on) {\n  } else { expect((await import(\"./g\")).g(3)).toBe(7); }\n});\n",
                ),
            ],
        ),
        (
            "a component behind a barrel",
            &FACTOR,
            "import { f } from \"./m\";\n",
            vec![
                COMPONENT,
                ("src/ui.ts", "export { default as G } from \"./G.vue\";\n"),
                (
                    "src/g.test.ts",
                    "import { expect, it } from \"vitest\";\nimport { G } from \"./ui\";\nit(\"b\", () => { expect(mount(G).text()).toBe(\"7\"); });\n",
                ),
            ],
        ),
        (
            "a caller in an assigned export",
            &FACTOR,
            "import { f } from \"./m\";\n",
            vec![
                g_ts!("export = { g: (n: number) => f(n) + 1 };\n"),
                (
                    "src/g.test.ts",
                    "import { expect, it } from \"vitest\";\nimport api = require(\"./g\");\nit(\"b\", () => { expect(api.g(3)).toBe(7); });\n",
                ),
            ],
        ),
        (
            "a directory that ends in a slash",
            &FACTOR,
            "import { f } from \"./m\";\nimport { g } from \"./lib/\";\nit(\"b\", () => { expect(g(3)).toBe(7); });\n",
            vec![(
                "src/lib/index.ts",
                "import { f } from \"../m\";\nexport function g(n: number) { return f(n) + 1; }\n",
            )],
        ),
        (
            "a hook",
            &FACTOR,
            "import { beforeEach } from \"vitest\";\nimport { f } from \"./m\";\nlet r: any;\nbeforeEach(() => { r = f(3); });\nit(\"b\", () => { expect(r).toBe(6); });\n",
            vec![],
        ),
        (
            "a wrapper in the test file",
            &FACTOR,
            "import { f } from \"./m\";\nconst run = (n: number) => f(n);\nit(\"b\", () => { expect(run(3)).toBe(6); });\n",
            vec![],
        ),
        (
            "a thrown error",
            &FACTOR,
            "import { f } from \"./m\";\nit(\"b\", () => { const r = f(3); if (r !== 6) throw new Error(\"bad\"); });\n",
            vec![],
        ),
        (
            "the same text with another local",
            &FACTOR,
            "import { f } from \"./m\";\nit(\"b\", () => { const n = 0; expect(f(n)).toBe(0); });\nit(\"c\", () => { const n = 100; const verify = expect; verify(f(n)).toBe(200); });\n",
            vec![],
        ),
        (
            "a caller, beside a changed return line",
            &BLOCK,
            "import { f } from \"./m\";\nimport { g as h } from \"./g\";\nit(\"b\", () => { expect(h(3)).toBe(7); });\n",
            vec![CALLER],
        ),
        (
            "a caller under another name",
            &FACTOR,
            "import { f } from \"./m\";\nimport { g as h } from \"./g\";\nit(\"b\", () => { expect(h(3)).toBe(7); });\n",
            vec![CALLER],
        ),
        (
            "a caller that is the default export",
            &FACTOR,
            "import { f } from \"./m\";\nimport h from \"./g\";\nit(\"b\", () => { expect(h(3)).toBe(7); });\n",
            vec![g_ts!("export default (n: number) => f(n) + 1;\n")],
        ),
        (
            "a caller from a package of the workspace",
            &FACTOR,
            "import { f } from \"./m\";\nimport { g } from \"@acme/core\";\nit(\"b\", () => { expect(g(3)).toBe(7); });\n",
            vec![
                CALLER,
                (
                    "package.json",
                    "{\"name\":\"root\",\"private\":true,\"workspaces\":[\"packages/*\"]}",
                ),
                (
                    "packages/core/package.json",
                    "{\"name\":\"@acme/core\",\"main\":\"src/index.ts\"}",
                ),
                (
                    "packages/core/src/index.ts",
                    "export { g } from \"../../../src/g\";\n",
                ),
            ],
        ),
        (
            "a caller that renames the function",
            &FACTOR,
            "import { f } from \"./m\";\nimport { g } from \"./g\";\nit(\"b\", () => { expect(g(3)).toBe(7); });\n",
            vec![(
                "src/g.ts",
                "import * as m from \"./m\";\nconst { f: h } = m;\nexport const ONE = 1, g = (n: number) => h(n) + ONE;\n",
            )],
        ),
        (
            "a caller in an exported object literal",
            &FACTOR,
            "import { f } from \"./m\";\nconst { g } = require(\"./g\");\nit(\"b\", () => { expect(g(3)).toBe(7); });\n",
            vec![(
                "src/g.js",
                "const { f } = require(\"./m\");\nmodule.exports = {\n  one: 1,\n  g: (n) => f(n) + 1,\n};\n",
            )],
        ),
        (
            "a caller that comes back through the function's own module",
            &CYCLE,
            "import { f, k } from \"./m\";\nit(\"b\", () => { expect(k(3)).toBe(7); });\n",
            vec![CALLER],
        ),
        (
            "a member of an object that calls it",
            &FACTOR,
            "import { f } from \"./m\";\nimport { g } from \"./g\";\nit(\"b\", () => { expect(g(3)).toBe(7); });\n",
            vec![g_ts!(
                "const api = {\n  g(n: number) {\n    return f(n) + 1;\n  },\n};\nexport const { g } = api;\n"
            )],
        ),
        (
            "a global that calls it",
            &FACTOR,
            "import { f } from \"./m\";\nimport \"./g\";\nit(\"b\", () => { expect((globalThis as any).g(3)).toBe(7); });\n",
            vec![g_ts!("(globalThis as any).g = (n: number) => f(n) + 1;\n")],
        ),
        (
            "a caller that takes the whole of an alias",
            &FACTOR,
            "import { f } from \"./m\";\nimport { g } from \"./g\";\nit(\"b\", () => { expect(g(3)).toBe(7); });\n",
            vec![
                ("tsconfig.json", ALIASES),
                ("src/index.ts", "export * from \"./m\";\n"),
                (
                    "src/g.ts",
                    "import * as lib from \"@lib\";\nexport const g = (n: number) => lib.f(n) + 1;\n",
                ),
            ],
        ),
        (
            "a caller of a module that is exported as one name",
            &FACTOR,
            "import { f } from \"./m\";\nimport { g } from \"./g\";\nit(\"b\", () => { expect(g(3)).toBe(7); });\n",
            vec![
                ("src/index.ts", "export * as utils from \"./m\";\n"),
                (
                    "src/g.ts",
                    "import { utils } from \"./index\";\nexport function g(n: number) {\n  return utils.f(n) + 1;\n}\n",
                ),
            ],
        ),
        (
            "a caller that loads the module when it runs",
            &FACTOR,
            "import { f } from \"./m\";\nimport { g } from \"./g\";\nit(\"b\", async () => { expect(await g(3)).toBe(7); });\n",
            vec![(
                "src/g.ts",
                "export function g(n: number) { return import(\"./m\").then((m) => m.f(n) + 1); }\n",
            )],
        ),
        (
            "a module of callers exported under its import name",
            &FACTOR,
            "import { f } from \"./m\";\nimport { math } from \"./api\";\nit(\"b\", () => { expect(math.g(3)).toBe(7); });\n",
            vec![
                CALLER,
                (
                    "src/api.ts",
                    "import * as math from \"./g\";\nexport { math };\n",
                ),
            ],
        ),
        (
            "an alias of the nearest configuration",
            &FACTOR,
            "import { f } from \"./m\";\nimport { g } from \"@lib\";\nit(\"b\", () => { expect(g(3)).toBe(7); });\n",
            vec![
                (
                    "src/tsconfig.json",
                    "{\"compilerOptions\":{\"paths\":{\"@lib\":[\"./inner/index.ts\"]}}}",
                ),
                ("src/inner/index.ts", "export * from \"./g\";\n"),
                (
                    "src/inner/g.ts",
                    "import { f } from \"../m\";\nexport function g(n: number) { return f(n) + 1; }\n",
                ),
            ],
        ),
        (
            "imports from the base folder",
            &FACTOR,
            "import { f } from \"./m\";\nimport { h } from \"h\";\nit(\"b\", () => { expect(h(3)).toBe(7); });\n",
            vec![
                (
                    "tsconfig.json",
                    "{\"compilerOptions\":{\"baseUrl\":\"src\"}}",
                ),
                (
                    "src/g.ts",
                    "import { f } from \"m\";\nexport function g(n: number) { return f(n) + 1; }\n",
                ),
                (
                    "src/h.ts",
                    "import { g } from \"g\";\nexport const h = (n: number) => g(n);\n",
                ),
            ],
        ),
        (
            "a class that is handed the module",
            &FACTOR,
            "import { f } from \"./m\";\nimport h, {\n  other,\n} from \"./g\";\nit(\"b\", () => { expect(new h().run(3)).toBe(7 * other); });\n",
            vec![(
                "src/g.ts",
                "import * as math from \"./m\";\nexport default class S {\n  constructor(private readonly deps = math) {}\n  run(n: number) {\n    return this.deps.f(n) + 1;\n  }\n}\nexport const other = 1;\n",
            )],
        ),
        (
            "a class field",
            &FACTOR,
            "import { f } from \"./m\";\nclass Held {\n  v = f(3);\n}\nit(\"b\", () => { check(new Held().v); });\n",
            vec![],
        ),
        (
            "a promise the runner waits for",
            &FACTOR,
            "import { f } from \"./m\";\nconst chk = (v: number) => { if (v !== 6) throw new Error(\"bad\"); };\nit(\"b\", () => Promise.resolve(3).then((n) => f(n)).then(chk));\n",
            vec![],
        ),
        (
            "a spread local",
            &FACTOR,
            "import { f } from \"./m\";\nit(\"b\", () => { const r: any = f(3); check(...r); });\n",
            vec![],
        ),
        (
            "the second name of a declaration",
            &FACTOR,
            "import { f } from \"./m\";\nit(\"b\", () => { const a = 6, r = f(3); check(a, r); });\n",
            vec![],
        ),
    ] {
        let class = class_beside(edit, &file(&format!("{tests}{blind}")), &files)
            .map_err(|error| format!("{name}: {error}"))?;
        if class == "weakly_exposed" {
            return Err(format!("{name}: {class}"));
        }
    }
    // The direct test alone, and beside a caller that no test runs.
    let alone = file(&format!("import {{ f }} from \"./m\";\n{blind}"));
    assert_class(
        &[
            ("alone", &FACTOR, alone.clone()),
            ("on a line of its own", &BLOCK, alone.clone()),
            ("Windows line endings", &FACTOR, alone.replace('\n', "\r\n")),
            ("an unused caller", &inside, alone),
            (
                "a local of each test",
                &FACTOR,
                file(
                    "import { f } from \"./m\";\nit(\"a\", () => {\n  const r = f(0);\n  expect(r).toBe(0);\n});\nit(\"b\", () => {\n  const r = [1].length;\n  expect(r).toBe(1);\n});\n",
                ),
            ),
        ],
        "weakly_exposed",
    )
}

/// Callers of callers, however the files are named.
#[test]
fn a_long_chain_of_callers_is_followed_to_its_test() -> Result<(), String> {
    const DEPTH: usize = 20;
    let modules: Vec<(String, String)> = (0..=DEPTH)
        .map(|at| {
            let (from, callee) = match at {
                0 => ("m".to_string(), "f".to_string()),
                _ => (format!("c{}", at - 1), format!("g{}", at - 1)),
            };
            (
                format!("src/c{at}.ts"),
                format!(
                    "import {{ {callee} }} from \"./{from}\";\nexport function g{at}(n: number) {{ return {callee}(n); }}\n"
                ),
            )
        })
        .collect();
    let last = format!(
        "import {{ expect, it }} from \"vitest\";\nimport {{ g{DEPTH} }} from \"./c{DEPTH}\";\nit(\"b\", () => {{ expect(g{DEPTH}(3)).toBe(6); }});\n"
    );
    let mut files: Vec<(&str, &str)> = modules
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    files.push(("src/last.test.ts", &last));
    let direct = file("import { f } from \"./m\";\nit(\"a\", () => { expect(f(0)).toBe(0); });\n");
    match class_beside(&FACTOR, &direct, &files)?.as_str() {
        "exposed" => Ok(()),
        class => Err(format!("the last caller is tested, but reads {class}")),
    }
}

/// A barrel hands on what each caller gains at once, however many modules load
/// it, so the search still has an answer in an ordinary workspace.
#[test]
fn callers_behind_a_barrel_of_many_modules_are_followed() -> Result<(), String> {
    let mut modules = vec![(
        "src/index.ts".to_string(),
        (0..20)
            .map(|at| format!("export * from \"./c{at}\";\n"))
            .collect::<String>()
            + "export * from \"./m\";\nexport const util = 1;\n",
    )];
    modules.extend((0..20).map(|at| {
        (
            format!("src/c{at}.ts"),
            format!(
                "import {{ f }} from \"./index\";\nexport const g{at} = (n: number) => f(n);\n"
            ),
        )
    }));
    modules.extend((0..450).map(|at| {
        (
            format!("src/u{at}.ts"),
            format!("import {{ util }} from \"./index\";\nexport const u{at} = util + {at};\n"),
        )
    }));
    let files: Vec<(&str, &str)> = modules
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let direct = file("import { f } from \"./m\";\nit(\"a\", () => { expect(f(0)).toBe(0); });\n");
    match class_beside(&FACTOR, &direct, &files)?.as_str() {
        "weakly_exposed" => Ok(()),
        class => Err(format!("no test runs a caller: {class}")),
    }
}

const ALIASES: &str = "{\"compilerOptions\":{\"baseUrl\":\".\",\"paths\":{\"@/*\":[\"src/*\"],\"@lib\":[\"src/index.ts\"]}}}";

/// #22003, the other way round: nothing here runs the caller, so the blind
/// direct test still earns no credit.
#[test]
fn a_caller_no_test_runs_is_no_reason_to_keep_credit() -> Result<(), String> {
    // Not all ASCII, and a library function has the name of a caller below.
    let direct = "// caf\u{e9} \u{2014} nothing\nimport { join } from \"node:path\";\nimport { f } from \"./m\";\nit(\"a\", () => { expect(f(0)).toBe(0); });\n";
    for (name, files) in [
        (
            "a library function of the same name",
            vec![g_ts!("export function join(n: number) { return f(n); }\n")],
        ),
        (
            "a test that runs the caller and checks nothing",
            vec![
                PLAIN_CALLER,
                g_test!("it(\"g\", () => {\n  g(5);\n  expect(1 + 1).toBe(2);\n});\n"),
            ],
        ),
        (
            "a test that speaks of a component",
            vec![(
                "src/h.test.ts",
                "import { expect, it } from \"vitest\";\n// \"Widget.vue\"\n// import W from \"./Widget.vue\";\nit(\"h\", () => { expect(\"Foo.vue\".length).toBe(7); });\n",
            )],
        ),
        (
            "a test that loads data and speaks of imports",
            vec![(
                "src/h.test.ts",
                "import path from \"node:path\";\nimport { expect, it } from \"vitest\";\n// we cannot require(esm) here\nit(\"rejects import() calls\", () => { expect(require(path.join(__dirname, \"a.json\"))).toEqual({}); });\n",
            )],
        ),
        (
            "a test that runs a generic caller and checks nothing",
            vec![
                g_ts!("export function g<T>(n: number) { return !!(f(n) > 2); }\n"),
                g_test!("it(\"g\", () => {\n  g(5);\n});\n"),
            ],
        ),
        (
            "a test that runs the caller twice without semicolons",
            vec![
                (
                    "src/g.ts",
                    "import { f } from \"./m\"\nexport function g(n: number) { return f(n) }\n",
                ),
                (
                    "src/g.test.ts",
                    "import { expect, it } from \"vitest\"\nimport { g } from \"./g\"\nit(\"g\", () => {\n  g(5)\n  g(6)\n  expect(true).toBe(true)\n})\n",
                ),
            ],
        ),
        (
            "a test that replaces the function's module",
            vec![
                PLAIN_CALLER,
                g_test!(
                    "vi.mock(\"./m\", () => ({ f: () => 1 }));\nit(\"g\", () => { expect(g(5)).toBe(1); });\n"
                ),
            ],
        ),
        ("no other file", vec![]),
        (
            "another file with the name of the caller's",
            vec![
                (
                    "src/users/service.ts",
                    "import { f } from \"../m\";\nexport function create(n: number) { return f(n); }\n",
                ),
                (
                    "src/orders/service.ts",
                    "export function create(n: number) { return n; }\n",
                ),
                (
                    "src/o.test.ts",
                    "import { expect, it } from \"vitest\";\nimport { create } from \"./orders/service\";\nit(\"o\", () => { expect(create(1)).toBe(1); });\n",
                ),
            ],
        ),
        (
            "a type of the caller's module",
            vec![
                g_ts!("export type R = number;\nexport function g(n: number) { return f(n); }\n"),
                (
                    "src/r.test.ts",
                    "import { expect, it } from \"vitest\";\nimport type { R } from \"./g\";\nit(\"r\", () => { const r: R = 1; expect(r).toBe(1); });\n",
                ),
            ],
        ),
        (
            "a member of the same name on something else",
            vec![
                (
                    "src/g.ts",
                    "import { other } from \"./m\";\nexport function h(x: any) { return x.f(1); }\n",
                ),
                (
                    "src/h.test.ts",
                    "import { expect, it } from \"vitest\";\nimport { h } from \"./g\";\nit(\"h\", () => { expect(h({ f: () => 1 })).toBe(1); });\n",
                ),
            ],
        ),
        (
            "a test of another file, loaded by an alias",
            vec![
                ("tsconfig.json", ALIASES),
                ("src/parse.ts", "export const parse = (s: string) => s;\n"),
                (
                    "src/p.test.ts",
                    "import { expect, it } from \"vitest\";\nimport { parse } from \"@/parse\";\nit(\"p\", () => { const f = \"x\"; expect(parse(f)).toBe(\"x\"); });\n",
                ),
            ],
        ),
        (
            "a key and a comment that spell its name",
            vec![
                PLAIN_CALLER,
                (
                    "src/r.test.ts",
                    "import { expect, it } from \"vitest\";\nimport { other } from \"./m\";\n// unlike 'f', this one is constant\nit(\"r\", () => { const s = { f: 1 }; expect(s).toEqual({ f: other }); });\n",
                ),
            ],
        ),
        (
            "a string that spells the name of the caller's file",
            vec![
                (
                    "src/user.ts",
                    "import { f } from \"./m\";\nexport function save(n: number) { return f(n); }\n",
                ),
                (
                    "src/db.ts",
                    "export const db = { save: (role: string) => role };\n",
                ),
                (
                    "src/r.test.ts",
                    "import { expect, it } from \"vitest\";\nimport { db } from \"./db\";\nit(\"r\", () => { const role = \"user\"; expect(db.save(role)).toBe(\"user\"); });\n",
                ),
            ],
        ),
        (
            "a default export that uses another function",
            vec![
                (
                    "src/o.ts",
                    "import { other } from \"./m\";\nexport default function main(n: number) { return other + n; }\n",
                ),
                (
                    "src/o.test.ts",
                    "import { expect, it } from \"vitest\";\nimport main from \"./o\";\nit(\"o\", () => { expect(main(3)).toBe(4); });\n",
                ),
            ],
        ),
        (
            "a type taken from the caller by an alias",
            vec![
                CALLER,
                ("tsconfig.json", ALIASES),
                (
                    "src/h.test.ts",
                    "import { expect, it } from \"vitest\";\nimport type {\n  g,\n} from \"@/g\";\nconst h: typeof g = () => 1;\nit(\"h\", () => { expect(h(1)).toBe(1); });\n",
                ),
            ],
        ),
        (
            "a skipped test of the caller",
            vec![
                CALLER,
                (
                    "src/g.test.ts",
                    "import { describe, expect, it } from \"vitest\";\nimport { h } from \"../it/utils\";\nimport { g } from \"./g\";\nit.skip(\"g\", () => { expect(g(3)).toBe(7); });\n",
                ),
            ],
        ),
        (
            "a skipped suite of the caller, with a skipped test in it",
            vec![
                CALLER,
                (
                    "src/g.test.ts",
                    "import { describe, expect, it } from \"vitest\";\nimport { g } from \"./g\";\ndescribe.skip(\"g\", () => {\n  it.skip(\"é\", () => { expect(g(3)).toBe(7); });\n  it(\"h\", () => { expect(g(4)).toBe(9); });\n});\n",
                ),
            ],
        ),
        (
            "a test of the caller switched off by xit",
            vec![
                CALLER,
                (
                    "src/g.test.ts",
                    "import { g } from \"./g\";\nxit(\"g\", () => { expect(g(3)).toBe(7); });\n",
                ),
            ],
        ),
        (
            "a neighbour of the caller, in a module that prints",
            vec![
                g_ts!(
                    "console.log(f(1));\nexport function g(n: number) { return f(n); }\nexport const h = () => 1;\n"
                ),
                (
                    "src/h.test.ts",
                    "import { expect, it } from \"vitest\";\nimport { h } from \"./g\";\nit(\"h\", () => { expect(h()).toBe(1); });\n",
                ),
            ],
        ),
    ] {
        for edit in [&FACTOR, &BLOCK] {
            let class = class_beside(edit, &file(direct), &files)
                .map_err(|error| format!("{name}: {error}"))?;
            if class != "weakly_exposed" {
                return Err(format!("{name}: {class}"));
            }
        }
    }
    Ok(())
}

/// `export default function f` behind a barrel that names it.
#[test]
fn a_default_export_a_barrel_names_is_followed() -> Result<(), String> {
    for source in [
        "export default function f(n: number) {\n  return @@;\n}\n",
        "export default function f<T>(n: number) {\n  return @@;\n}\n",
    ] {
        let edit = Edit { source, ..FACTOR };
        let direct = file("import f from \"./m\";\nit(\"a\", () => { expect(f(0)).toBe(0); });\n");
        let alone = class_beside(&edit, &direct, &[])?;
        let tested = class_beside(
            &edit,
            &direct,
            &[
                ("src/index.ts", "export { default as dbl } from \"./m\";\n"),
                (
                    "src/g.ts",
                    "import { dbl } from \"./index\";\nexport const g = (n: number) => dbl(n) + 1;\n",
                ),
                CALLER_TEST,
            ],
        )?;
        if (alone.as_str(), tested.as_str()) != ("weakly_exposed", "exposed") {
            return Err(format!(
                "{source}: {alone} alone, {tested} beside g.test.ts"
            ));
        }
    }
    Ok(())
}

/// A skipped test in the file of the blind one, under a name for the owner and
/// under a name for its result.
#[test]
fn a_skipped_check_is_no_reason_to_keep_credit() -> Result<(), String> {
    let blind = "import { f } from \"./m\";\nit(\"a\", () => { expect(f(0)).toBe(0); });\n";
    let cases: Vec<(&str, &Edit, String)> = [
        (
            "a wrapper only a skipped test uses",
            "const run = (n: number) => f(n);\nit.skip(\"b\", () => { expect(run(3)).toBe(6); });\n",
        ),
        (
            "a result only a skipped test checks",
            "it.skip(\"b\", () => { const r = f(3); check(r); });\n",
        ),
        (
            "a check in a test that Playwright skips",
            "test.fixme(\"b\", () => { expect(f(3)).toBe(6); });\n",
        ),
    ]
    .into_iter()
    .map(|(name, rest)| (name, &FACTOR, file(&format!("{blind}{rest}"))))
    .collect();
    assert_class(&cases, "weakly_exposed")?;
    for (test, expected) in [
        ("(t) => { t.skip(\"later\"); @@ }", "weakly_exposed"),
        ("({ skip }) => { skip(); @@ }", "weakly_exposed"),
        ("function () { this.skip(); @@ }", "weakly_exposed"),
        ("(t) => { t.skip(\"a\" === os, \"b\"); @@ }", "exposed"),
        ("(t) => { test.skip(); @@ }", "exposed"),
        ("(t) => { t.signal.aborted && t.skip(); @@ }", "exposed"),
        ("function () { this.ready || this.skip(); @@ }", "exposed"),
        ("(t) => { @@ t.skip(); }", "exposed"),
        ("(t) => { db.skip(); if (slow) t.skip(); @@ }", "exposed"),
    ] {
        let test = test.replace("@@", "expect(f(3)).toBe(6);");
        let found = class_of(&BLOCK, &file(&format!("{blind}it(\"db\", {test});\n")))?;
        if found != expected {
            return Err(format!("{test}: {found}"));
        }
    }
    Ok(())
}

/// #21629 beside #22003: a test whose assertions always pass checks nothing
/// that it runs, unless it hands the value to something else.
#[test]
fn an_assertion_that_always_passes_is_no_reason_to_keep_credit() -> Result<(), String> {
    let class = |rest: &str| {
        class_of(
            &BLOCK,
            &file(&format!(
                "import {{ f }} from \"./m\";\nit(\"a\", () => {{ expect(f(0)).toBe(0); }});\n{rest}"
            )),
        )
    };
    for (body, expected) in [
        ("f(3);\n  expect(\"é\").toBe(\"é\");", "weakly_exposed"),
        (
            "if (f(3) !== 6) {\n    expect(1).toBe(1);\n  }",
            "weakly_exposed",
        ),
        (
            "const r = f(3);\n  check(r);\n  expect(1).toBe(1);",
            "exposed",
        ),
        ("last = f(3);\n  expect(1).toBe(1);", "exposed"),
        (
            "const label = f(3);\n  expect(1).toBe(1);",
            "weakly_exposed",
        ),
        ("f(3).then(check);\n  expect(1).toBe(1);", "exposed"),
        ("assert.isAbove(f(3), 5);\n  expect(1).toBe(1);", "exposed"),
        ("check!(f(3));\n  expect(1).toBe(1);", "exposed"),
        (
            "const r: number = f(3);\n  assert.isAbove(r, 5);\n  expect(1).toBe(1);",
            "exposed",
        ),
        (
            "const done = f(3).then(check);\n  expect(1).toBe(1);",
            "exposed",
        ),
        ("if (f(3) !== 6) last++;\n  expect(1).toBe(1);", "exposed"),
    ] {
        let rest = format!(
            "let last = 0;\nit(\"b\", () => {{\n  {body}\n}});\nafterEach(() => {{ check(last); }});\n"
        );
        for rest in [rest.replace("() => {\n", "function () {\n"), rest] {
            let found = class(&rest)?;
            if found != expected {
                return Err(format!("{rest}: {found}"));
            }
        }
    }
    Ok(())
}

/// #22003 for a method: the instance runs it, so the uses of the instance
/// decide, not the class that made it.
#[test]
fn a_method_is_run_where_its_instance_is_used() -> Result<(), String> {
    const ADD: Edit = Edit {
        source: "export class Cart {\n  total = 0;\n  add(n: number): number {\n    this.total += @@;\n    return this.total;\n  }\n}\n",
        old: "n",
        new: "n * 2",
    };
    let hook = "let cart: Cart;\nbeforeEach(() => { cart = new Cart(); });\nit(\"a\", () => { expect(cart.add(0)).toBe(0); });\n";
    let local = "it(\"a\", () => { const cart = new Cart(); expect(cart.add(0)).toBe(0); });\n";
    let check = "const check = expect;\n";
    for (name, tests, expected) in [
        ("one local instance", local.to_string(), "weakly_exposed"),
        ("one instance of a hook", hook.to_string(), "weakly_exposed"),
        (
            "a check of another instance",
            format!(
                "{check}{local}it(\"b\", () => {{ const c = new Cart(); check(c.add(5)).toBe(5); }});\n"
            ),
            "exposed",
        ),
        (
            "a statement on the instance of a hook",
            format!(
                "{check}{hook}it(\"b\", () => {{ cart.add(5); check(cart.total).toBe(5); }});\n"
            ),
            "exposed",
        ),
        (
            "an instance of a subclass",
            format!(
                "{check}{local}class Big extends Cart {{}}\nit(\"b\", () => {{ const c = new Big(); check(c.add(5)).toBe(5); }});\n"
            ),
            "exposed",
        ),
    ] {
        let test = format!(
            "import {{ beforeEach, expect, it }} from \"vitest\";\nimport {{ Cart }} from \"./m\";\n{tests}"
        );
        let class = class_beside(&ADD, &test, &[]).map_err(|error| format!("{name}: {error}"))?;
        if class != expected {
            return Err(format!("{name}: {class}"));
        }
    }
    Ok(())
}

/// A function that declares it returns a `boolean`.
const DECLARED: Edit = Edit {
    source: r#"export const both = (n: number, m: number): boolean => @@;
"#,
    old: "n > 1 && m > 1",
    new: "n > 1 || m > 1",
};

/// The same function without a declared result.
const UNDECLARED: Edit = Edit {
    source: r#"export const both = (n: number, m: number) => @@;
"#,
    old: "n > 1 && m > 1",
    new: "n > 1 || m > 1",
};

/// A test of `both` with `body`.
fn both_test(body: &str) -> String {
    format!(
        "import assert from \"node:assert\";\nimport * as chai from \"chai\";\nimport {{ expect, it }} from \"vitest\";\nimport {{ both }} from \"./m\";\nit(\"checks\", () => {{\n  {body}\n}});\n"
    )
}

/// #21991: `!` loses nothing of a `boolean`, so a negated answer compared with
/// `true` or `false` is as exact as the plain one. Each row stands for a call
/// on which the versions differ (`2, 0`), and for one on which they agree
/// (`2, 2`): that one passes on both versions.
#[test]
fn a_negated_boolean_answer_is_judged_like_the_plain_one() -> Result<(), String> {
    let mut caught = Vec::new();
    let mut blind = Vec::new();
    for body in [
        "expect(both(@)).toBe(true);",
        "expect(!both(@)).toBe(false);",
        "expect(!!both(@)).toEqual(true);",
        "assert.strictEqual(!both(@), false);",
        "assert.ok(both(@));",
        "expect(both(@)).not.toBeFalsy();",
        "expect(!both(@)).not.toBeTruthy();",
        "chai.expect(both(@)).to.be.ok;",
        "chai.expect(!both(@)).to.not.be.ok;",
        "const bad = !both(@);\n  expect(bad).not.toBeTruthy();",
        "const bad = !both(@); expect(bad).toBe(false);",
        "let bad = !both(@);\n  expect(bad).toBe(false);",
        "const r = both(@); expect(!r).toBe(false);",
        "const good = both(@); assert.ok(good);",
    ] {
        caught.push((body, &DECLARED, both_test(&body.replace('@', "2, 0"))));
        blind.push((body, &DECLARED, both_test(&body.replace('@', "2, 2"))));
    }
    assert_class(&caught, "exposed")?;
    assert_class(&blind, "weakly_exposed")
}

/// Without a declared `boolean`, `!` may fold two different answers into one.
#[test]
fn a_negated_answer_of_unknown_type_stays_a_smoke_check() -> Result<(), String> {
    let cases = [
        "expect(!both(2, 0)).toBe(false);",
        "const bad = !both(2, 0); expect(bad).toBe(false);",
    ]
    .map(|body| (body, &UNDECLARED, both_test(body)));
    assert_class(&cases, "weakly_exposed")
}

/// #21991: the rules that withdraw credit from a plain check withdraw it from
/// the negated and the truthiness form too, on edits ripr judges without
/// running both versions. A boundary edit is credited at its boundary only.
#[test]
fn other_edits_judge_a_negated_answer_like_the_plain_one() -> Result<(), String> {
    const AT_LEAST: Edit = Edit {
        source: "export const both = (n: number, m: number): boolean => @@;\n",
        old: "n >= 18",
        new: "n > 18",
    };
    const TEXT: Edit = Edit {
        source: "export function both(n: string): boolean {\n  return @@;\n}\n",
        old: "n.toLowerCase() === \"x\"",
        new: "n === \"x\"",
    };
    const WHOLE: Edit = Edit {
        source: "export function both(n: number, m: number): boolean {\n  return @@;\n}\n",
        old: "Number.isInteger(n) || m > 3",
        new: "Number.isInteger(n) && m > 3",
    };
    const LOOSE: Edit = Edit {
        source: "export function both(n: number): boolean {\n  return @@;\n}\n",
        old: "n === 3",
        new: "n == 3",
    };
    // `@` stands for the arguments, `%` for `!` where the answer is `false`.
    let forms = [
        "expect(!both(@)).toBe(NOT);",
        "assert.ok(%both(@));",
        "expect(%both(@)).not.toBeFalsy();",
        "const bad = !both(@);\n  expect(bad).toBe(NOT);",
        "const good = %both(@);\n  assert.ok(good);",
        "expect(both(@)).toBe(IS);\n  expect(!both(@)).toBe(NOT);",
    ];
    let row = |form: &'static str, edit: &'static Edit, arguments: &str, answer: bool| {
        let body = form
            .replace('@', arguments)
            .replace('%', if answer { "" } else { "!" })
            .replace("NOT", if answer { "false" } else { "true" })
            .replace("IS", if answer { "true" } else { "false" });
        (form, edit, both_test(&body))
    };
    let mut caught = Vec::new();
    let mut blind = Vec::new();
    for form in forms {
        caught.push(row(form, &AT_LEAST, "18, 0", true));
        blind.push(row(form, &AT_LEAST, "30, 0", true));
        blind.push(row(form, &TEXT, "\"x\"", true));
    }
    for form in &forms[..3] {
        blind.push(row(form, &WHOLE, "1.5, 1", false));
        blind.push(row(form, &LOOSE, "3", true));
    }
    assert_class(&caught, "exposed")?;
    assert_class(&blind, "weakly_exposed")
}

/// Beside a check that passes on both versions, a negated local whose check
/// the rule does not read may be the one that notices the edit, so the credit
/// stays (#21991).
#[test]
fn a_negated_local_the_rule_does_not_read_keeps_the_credit() -> Result<(), String> {
    let mut cases = Vec::new();
    for (edit, body) in [
        (
            &DECLARED,
            "const bad: boolean = !both(2, 0);\n  expect(bad).toBe(false);",
        ),
        (
            &DECLARED,
            "const bad = !both(2, 0); // the bad pair\n  expect(bad).toBe(false);",
        ),
        (
            &DECLARED,
            "const bad = !both(2, 0);\n  assert.ok(bad === false);",
        ),
        (
            &UNDECLARED,
            "const bad = !both(2, 0);\n  expect(bad).toBe(false);",
        ),
    ] {
        let body = format!("{body}\n  expect(both(2, 2)).toBe(true);");
        cases.push((body.clone(), edit, both_test(&body)));
    }
    let named: Vec<_> = cases
        .iter()
        .map(|(name, edit, test)| (name.as_str(), *edit, test.clone()))
        .collect();
    assert_class(&named, "exposed")?;

    // Another file may check what this one exports.
    let test = both_test("expect(both(2, 2)).toBe(true);");
    let other = "import { expect, it } from \"vitest\";\nimport { bad } from \"./m.test\";\nit(\"other\", () => {\n  expect(bad).toBe(false);\n});\n";
    let class = class_beside(
        &DECLARED,
        &format!("{test}export const bad = !both(2, 0);\n"),
        &[("src/other.test.ts", other)],
    )?;
    assert_eq!(class, "exposed");
    Ok(())
}

/// #22251: a non-ASCII letter or Windows line ends move bytes, not meaning.
/// The input both versions agree on stays weak, and one that tells them apart
/// stays exposed.
#[test]
fn other_letters_and_line_ends_keep_the_reading() -> Result<(), String> {
    for (input, want, class) in [("0", "0", "weakly_exposed"), ("3", "9", "exposed")] {
        let test = |title: &str, above: &str, below: &str| {
            file(&format!(
                "import {{ f }} from \"./m\";\n{above}it(\"{title}\", () => {{ expect(f({input})).toBe({want}); }});\n{below}"
            ))
        };
        assert_class(
            &[
                ("a comment above", &FACTOR, test("c", "// caf\u{e9}\n", "")),
                (
                    "a comment below",
                    &FACTOR,
                    test("c", "", "// \u{65e5}\u{672c}\n"),
                ),
                ("a title", &FACTOR, test("na\u{ef}ve \u{1f600}", "", "")),
                (
                    "a string",
                    &FACTOR,
                    test("c", "const name = \"\u{e9}\";\n", ""),
                ),
                (
                    "Windows line ends",
                    &FACTOR,
                    test("c", "// a\n\n", "").replace('\n', "\r\n"),
                ),
                (
                    "both",
                    &FACTOR,
                    test("\u{e9}", "// \u{e9}\n", "").replace('\n', "\r\n"),
                ),
            ],
            class,
        )
        .map_err(|error| format!("f({input}): {error}"))?;
    }
    Ok(())
}

/// #22251: a no-break space beside the owner's name does not hide a check
/// ripr did not read, and wide spaces elsewhere leave the reading as it was.
#[test]
fn a_wide_space_reads_as_a_space() -> Result<(), String> {
    let unread = |space: &str| {
        file(&format!(
            "import {{ f }} from \"./m\";\nconst verify = expect;\nit(\"\u{e9}\", () => {{ expect(f(0)).toBe(0); verify({space}f(3)).toBe(9); }});\n"
        ))
    };
    assert_class(
        &[
            ("an ASCII space", &FACTOR, unread(" ")),
            ("a no-break space", &FACTOR, unread("\u{a0}")),
            ("an ideographic space", &FACTOR, unread("\u{3000}")),
            ("a zero-width no-break space", &FACTOR, unread("\u{feff}")),
        ],
        "exposed",
    )?;
    // The caller that a second test file checks. What that test notices is not
    // established, as for a function over several lines (#22299); a caller that is
    // not seen would leave `weakly_exposed`.
    let alone = file("import { f } from \"./m\";\nit(\"a\", () => { expect(f(0)).toBe(0); });\n");
    for space in [" ", "\u{a0}", "\u{3000}"] {
        let caller = format!(
            "import {{{space}f }} from \"./m\";\nexport const g = (n: number) =>{space}f(n) + 1;\n"
        );
        let class = class_beside(&FACTOR, &alone, &[("src/g.ts", &caller), CALLER_TEST])?;
        if class != "static_unknown" {
            return Err(format!("a caller with {space:?}: got {class}"));
        }
    }
    let read = |above: &str, space: &str| {
        file(&format!(
            "import {{ f }} from \"./m\";\n{above}\nit(\"c\", () => {{ expect({space}f(0)).toBe(0); }});\n"
        ))
    };
    assert_class(
        &[
            ("in a comment", &FACTOR, read("// a\u{a0}b", "")),
            (
                "in a regular expression",
                &FACTOR,
                read("const r = [/a\u{a0}b/, `t`];", ""),
            ),
            ("in other code", &FACTOR, read("const\u{3000}r = 1;", "")),
            ("beside a call it reads", &FACTOR, read("", "\u{a0}")),
        ],
        "weakly_exposed",
    )
}

/// #21502: a table in a constant, or a loop over rows, gives the expected side
/// too. Every row must hide the edit.
#[test]
fn a_table_that_holds_the_expected_value_is_read_by_its_rows() -> Result<(), String> {
    let edit = Edit {
        source: "export function half(n: number): number {\n  return @@;\n}\n",
        old: "Math.floor(n / 2)",
        new: "Math.floor(n / 3)",
    };
    let forms = |row: &str| {
        let cells = row.trim_matches(['[', ']']);
        let (input, want) = cells.split_once(", ").unwrap_or((cells, "0"));
        [
            format!("const rows = [{row}];\nit.each(rows)(\"c %#\", (n, want) => {{ expect(half(n)).toBe(want); }});\n"),
            format!("const rows = [{{ n: {input}, want: {want} }}];\nit.each(rows)(\"c %#\", ({{ n, want }}) => {{ expect(half(n)).toBe(want); }});\n"),
            format!("const rows = [{row}];\nfor (const [n, want] of rows) {{ it(\"c\" + n, () => {{ expect(half(n)).toBe(want); }}); }}\n"),
            format!("it(\"c\", () => {{ for (const [n, want] of [{row}]) {{ expect(half(n)).toBe(want); }} }});\n"),
            format!("it(\"c\", () => {{ for (const n of [0, {input}]) {{ expect(half(n)).toBe(n && {want}); }} }});\n"),
        ]
        .map(|body| file(&format!("import {{ half }} from \"./m\";\n{body}")))
    };
    for (row, class) in [("[1, 0]", "weakly_exposed"), ("[9, 3]", "exposed")] {
        let cases = forms(row).map(|test| (row, &edit, test));
        assert_class(&cases, class)?;
    }
    Ok(())
}

/// #21538: a cell may hold a list.
#[test]
fn a_list_in_a_table_row_is_read_like_any_other_cell() -> Result<(), String> {
    let edit = Edit {
        source: "export function total(xs: number[]): number {\n  return xs.filter((x) => @@).reduce((a, b) => a + b, 0);\n}\n",
        old: "x > 1",
        new: "x >= 1",
    };
    let test = |rows: &str| {
        file(&format!(
            "import {{ total }} from \"./m\";\nit.each([[{rows}]])(\"c\", (xs, want) => {{ expect(total(xs)).toBe(want); }});\n"
        ))
    };
    assert_class(&[("[3]", &edit, test("[3], 3"))], "weakly_exposed")?;
    assert_class(&[("[1, 3]", &edit, test("[1, 3], 4"))], "exposed")
}
