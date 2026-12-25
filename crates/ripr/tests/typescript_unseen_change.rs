//! An exact assertion on an input for which the old and the changed function
//! return the same value (#18936, #20427, #20428, #20429, #21000, #21212), or
//! in a test that returns before the changed line (#21282).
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

/// `label` gives the item what the added call writes.
const LABELLED: Edit = Edit {
    source: r#"export class Menu {
  group = "main";
  items: { group?: string }[] = [];
  open = true;
  label(item: { group?: string }) {
    item.group = this.group;
  }
  add(item: { group?: string } | boolean) {
    if (typeof item !== "object") {
      this.open = item;
      return this;
    }
    this.items.push(item);
@@
    return this;
  }
}
export function find(menu: Menu, name: string) {
  return menu.open ? name : null;
}
"#,
    old: "",
    new: "    this.label(item);",
};

/// The same class, with a function of the module that adds an item itself.
const LABELLED_FOR_ANOTHER: Edit = Edit {
    source: r#"export class Menu {
  group = "main";
  open = true;
  label(item: { group?: string }) {
    item.group = this.group;
  }
  add(item: { group?: string } | boolean) {
    if (typeof item !== "object") {
      this.open = item;
      return this;
    }
@@
    return this;
  }
}
export function find(menu: Menu, item: { group?: string }) {
  menu.add(item);
  return item.group;
}
"#,
    old: "",
    new: "    this.label(item);",
};

fn menu(rest: &str) -> String {
    format!(
        "import {{ expect, it }} from \"vitest\";\nimport {{ Menu, find }} from \"./m\";\nit(\"t\", () => {{\n  const menu = new Menu();\n  const item: {{ group?: string }} = {{}};\n{rest}}});\n"
    )
}

#[test]
fn a_line_no_exact_test_reaches_earns_no_exact_credit() -> Result<(), String> {
    assert_class(
        &[(
            "the only call returns first",
            &LABELLED,
            menu(
                "  menu.add(false);\n  const found = find(menu, \"help\");\n  expect(found).toBe(null);\n",
            ),
        )],
        "weakly_exposed",
    )
}

#[test]
fn a_line_an_exact_test_may_reach_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "the test reads what the line wrote",
                &LABELLED,
                menu("  menu.add(item);\n  expect(item.group).toBe(\"main\");\n"),
            ),
            (
                "one of two calls gets past the exit",
                &LABELLED,
                menu(
                    "  menu.add(false);\n  menu.add(item);\n  expect(item.group).toBe(\"main\");\n",
                ),
            ),
            (
                "another function runs the line",
                &LABELLED_FOR_ANOTHER,
                menu(
                    "  menu.add(false);\n  const found = find(menu, item);\n  expect(found).toBe(\"main\");\n",
                ),
            ),
        ],
        "exposed",
    )
}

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
                "an assertion no result reaches",
                &SUM,
                file(&body("if (r === 99) expect(r).toBe(3);")),
            ),
            (
                "an assertion below a return",
                &SUM,
                file(&body("if (r) return;\n  expect(r).toBe(3);")),
            ),
            (
                "a helper that ignores the result",
                &SUM,
                file(&body("expect(second(r, 3)).toBe(3);")),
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
            (
                "a text before the letter",
                &IMPORTED_FUNCTION,
                file(&LETTER.replace("Abc", "").replace("true", "false")),
            ),
            ("a row ends in two dashes", &DASHES, file(&rows("b--"))),
            ("an `it.each` row does", &DASHES, file(&each("b--"))),
            (
                "a text without the sign",
                &CAPTURED,
                file(&captured("ab", ":")),
            ),
            (
                "an assertion the result reaches",
                &SUM,
                file(&body("if (r === 3) expect(r).toBe(3);")),
            ),
            (
                "an assertion below a return not taken",
                &SUM,
                file(&body("if (!r) return;\n  expect(r).toBe(3);")),
            ),
            (
                "a helper that hands the result on",
                &SUM,
                file(&body("expect(second(3, r)).toBe(3);")),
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
                "\n  return x @@ 1000 && on;\n}\n"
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
    let test =
        || file("import { f } from \"./m\";\nit(\"t\", () => { expect(f(3)).toBe(false) });\n");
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
