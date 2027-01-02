//! A changed line that every exact test returns before (#21282,
//! RIPR-SPEC-0243).
//!
//! `menu.add(false)` leaves at `if (typeof item !== "object")`, before the
//! added `this.label(item);`. An exact assertion of that test, on whatever
//! value, passes with and without the line. A test that gets past the exit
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

/// The class of the one finding on the edited line when `src/m.test.ts` is
/// `test`. A `//- path` line in `test` starts another file.
fn class_of(edit: &Edit, test: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-line-never-reached-{}-{}",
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
    let mut files = test.split("//- ");
    write_file(root, "src/m.test.ts", files.next().unwrap_or_default())?;
    for file in files {
        let (path, text) = file.split_once('\n').ok_or("a file without text")?;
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

/// A test that hands the item to `put` of `src/put.ts`, which calls `add` as
/// `call` does, beside `rest`, further files.
fn menu_with_module(call: &str, rest: &str) -> String {
    format!(
        "import {{ put }} from \"./put\";\n{}//- src/put.ts\nexport function put(m: any, i: any) {{\n  {call};\n}}\n{rest}",
        menu("  menu.add(false);\n  put(menu, item);\n  expect(item.group).toBe(\"main\");\n")
    )
}

/// A test that hands the item to `put` of the helper file at `path`.
fn menu_with_helper(path: &str, helper: &str) -> String {
    let module = path.trim_end_matches(".ts");
    format!(
        "import {{ put }} from \"../{module}\";\n{}//- {path}\n{helper}",
        menu("  menu.add(false);\n  put(menu, item);\n  expect(item.group).toBe(\"main\");\n")
    )
}

fn menu(rest: &str) -> String {
    format!(
        "import {{ expect, it }} from \"vitest\";\nimport {{ Menu, find }} from \"./m\";\nit(\"t\", () => {{\n  const menu = new Menu();\n  const item: {{ group?: string }} = {{}};\n{rest}}});\n"
    )
}

/// The call returns before the line, and `find` never runs the owner.
const FIRST: &str =
    "  menu.add(false);\n  const found = find(menu, \"help\");\n  expect(found).toBe(null);\n";

#[test]
fn a_line_no_exact_test_reaches_earns_no_exact_credit() -> Result<(), String> {
    assert_class(
        &[
            ("the only call returns first", &LABELLED, menu(FIRST)),
            (
                // Another suite keeps its own calls to itself.
                "another test file names a method alike",
                &LABELLED,
                format!(
                    "{}//- src/set.test.ts\nimport {{ expect, it }} from \"vitest\";\nit(\"s\", () => {{\n  const seen = new Set();\n  seen.add({{}});\n  expect(seen.size).toBe(1);\n}});\n",
                    menu(FIRST)
                ),
            ),
            (
                "another test runs the line on an object of its own",
                &LABELLED,
                format!(
                    "{}it(\"other\", () => {{\n  const menu = new Menu();\n  menu.add({{}});\n}});\n",
                    menu(FIRST)
                ),
            ),
            (
                "another test runs the line on an object made in beforeEach",
                &LABELLED,
                format!(
                    "let all: Menu;\nbeforeEach(() => {{\n  all = new Menu();\n}});\nit(\"other\", () => {{\n  all.add({{}});\n}});\n{}",
                    menu(FIRST)
                ),
            ),
            (
                "the title is the owner's name",
                &LABELLED,
                menu(FIRST).replace("it(\"t\"", "it(\"add\""),
            ),
            (
                "a title before a time limit",
                &LABELLED,
                menu(FIRST)
                    .replace("it(\"t\"", "it(\"add\"")
                    .replace("});\n", "}, 1000);\n"),
            ),
            (
                "the suite's title is the owner's name",
                &LABELLED,
                format!(
                    "{}}});\n",
                    menu(FIRST).replace("it(\"t\"", "describe(\"add\", () => {\nit(\"t\"")
                ),
            ),
            (
                "a comment names the owner",
                &LABELLED,
                format!(
                    "{}//- src/note.ts\n// add an item with menu.add(item)\nexport const note = \"to add\";\n",
                    menu(FIRST)
                ),
            ),
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_line_an_exact_test_may_reach_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "a string beside the title is the owner's name",
                &LABELLED,
                menu(&format!(
                    "  const how = \"add\";\n  expect(how).toBe(\"add\");\n{FIRST}"
                ))
                .replace("it(\"t\"", "it(\"add\""),
            ),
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
                "the test loads a module by a call",
                &LABELLED,
                menu(
                    "  menu.add(false);\n  require(\"./setup\").open(menu);\n  const found = find(menu, \"help\");\n  expect(found).toBe(null);\n",
                ),
            ),
            (
                "a helper in a test directory runs the line",
                &LABELLED,
                menu_with_helper(
                    "test/helpers/put.ts",
                    "export const put = (m: any, i: any) => m.add(i);\n",
                ),
            ),
            (
                "a helper named like a test file runs the line",
                &LABELLED,
                menu_with_helper(
                    "test/put.test-helper.ts",
                    "export const put = (m: any, i: any) => m[\"add\"](i);\n",
                ),
            ),
            (
                "the test takes the owner from the object by a pattern",
                &LABELLED,
                menu(
                    "  menu.add(false);\n  const { add: put } = menu;\n  put.call(menu, item);\n  expect(item.group).toBe(\"main\");\n",
                ),
            ),
            (
                "an earlier test runs the line on a shared object",
                &LABELLED,
                format!(
                    "const shared: any = {{}};\nconst all = new Menu();\nit(\"first\", () => {{\n  all.add(shared);\n}});\n{}",
                    menu("  all.add(false);\n  expect(shared.group).toBe(\"main\");\n")
                ),
            ),
            (
                "an earlier test runs the line on an object made in beforeAll",
                &LABELLED,
                format!(
                    "const shared: any = {{}};\nlet all: Menu;\nbeforeAll(() => {{\n  all = new Menu();\n}});\nit(\"first\", () => {{\n  all.add(shared);\n}});\n{}",
                    menu("  all.add(false);\n  expect(shared.group).toBe(\"main\");\n")
                ),
            ),
            (
                "another module calls the owner in brackets",
                &LABELLED,
                menu_with_module("m[\"add\"](i)", ""),
            ),
            (
                "another module holds the owner's name in a constant",
                &LABELLED,
                menu_with_module("const key = 'add';\n  m[key](i)", ""),
            ),
            (
                "a module that ripr does not read calls the owner",
                &LABELLED,
                menu_with_module(
                    "m.add(i)",
                    "//- ripr.toml\n[languages]\nenabled = ['typescript']\n[languages.typescript]\nexcluded_file_patterns = ['src/put.ts']\n",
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

/// #23166: a constructor is called as `new Cart(..)`.
#[test]
fn a_guard_that_no_new_expression_enters_earns_no_exact_credit() -> Result<(), String> {
    const GUARDED: Edit = Edit {
        source: "export class Cart {\n  constructor(private readonly n: number) {\n    if (n < 0) {\n      throw new RangeError(\"@@\");\n    }\n    if (n > 5) {\n      throw new Error(\"low\");\n    }\n  }\n}\n",
        old: "LOW",
        new: "low",
    };
    const RETURNS_ONE: Edit = Edit {
        source: "export class Cart {\n  constructor(n: number) {\n    if (n < 0) {\n      throw new RangeError(\"@@\");\n    }\n  }\n}\nexport const refund = () => new Cart(-1);\n",
        old: "LOW",
        new: "low",
    };
    let cart = |import: &str, body: &str| {
        format!(
            "import {{ expect, it }} from 'vitest';\nimport {import} from './m';\nit('rejects', () => {{\n{body}}});\n"
        )
    };
    let named = |body: &str| cart("{ Cart }", body);
    assert_class(
        &[
            (
                "another guard throws it",
                &GUARDED,
                named("  expect(() => new Cart(9)).toThrow('low');\n"),
            ),
            (
                "under another name, with a type",
                &GUARDED,
                cart(
                    "{ Cart as Basket }",
                    "  let made: Basket | undefined;\n  expect(() => { made = new Basket(9); }).toThrow('low');\n  expect(made).toBeUndefined();\n",
                ),
            ),
        ],
        "weakly_exposed",
    )?;
    assert_class(
        &[
            (
                "the input enters the guard",
                &GUARDED,
                named("  expect(() => new Cart(-1)).toThrow('low');\n"),
            ),
            (
                "one of two inputs enters it",
                &GUARDED,
                named(
                    "  expect(() => new Cart(9)).toThrow('low');\n  expect(() => new Cart(-1)).toThrow('low');\n",
                ),
            ),
            (
                "the module builds one itself",
                &RETURNS_ONE,
                cart(
                    "{ Cart, refund }",
                    "  new Cart(1);\n  expect(() => refund()).toThrow('low');\n",
                ),
            ),
        ],
        "exposed",
    )
}
