//! An assertion that passes on both versions of an edit is no evidence,
//! however the test file names the function (#22743): imported, renamed, a
//! default import, required whole, or a member of a namespace. Every case
//! runs `ripr check`, the production path, and was run with Vitest on both
//! versions.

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

/// One edit: `@@` in the body of `up(s)` stands for `old`, then `new`.
struct Edit {
    body: &'static str,
    old: &'static str,
    new: &'static str,
}

const LINE: Edit = Edit {
    body: "  return @@;\n",
    old: "s.toLowerCase()",
    new: "s.toUpperCase()",
};
const BRANCH: Edit = Edit {
    body: "  if (@@) {\n    return \"big\";\n  }\n  return \"small\";\n",
    old: "s > 5",
    new: "s >= 5",
};
const CONSTANT: Edit = Edit {
    body: "  const w = @@;\n  return s > 100 ? w : 0;\n",
    old: "s * 2",
    new: "s * 3",
};

/// How a module exports `up` and a test names it.
struct Form {
    name: &'static str,
    /// What stands before `function up` and after it.
    export: (&'static str, &'static str),
    load: &'static str,
    /// What the test calls.
    call: &'static str,
}

const WHOLE: (&str, &str) = ("", "module.exports = up;\n");
const PART: (&str, &str) = ("", "module.exports = { up };\n");
const FORMS: [Form; 11] = [
    Form {
        name: "named import",
        export: ("export ", ""),
        load: "import { up } from \"./m\";",
        call: "up",
    },
    Form {
        name: "renamed import",
        export: ("export ", ""),
        load: "import { up as big } from \"./m\";",
        call: "big",
    },
    Form {
        name: "namespace import",
        export: ("export ", ""),
        load: "import * as fn from \"./m\";",
        call: "fn.up",
    },
    Form {
        name: "default import",
        export: ("export default ", ""),
        load: "import up from \"./m\";",
        call: "up",
    },
    Form {
        name: "renamed default import",
        export: ("export default ", ""),
        load: "import big from \"./m\";",
        call: "big",
    },
    Form {
        name: "picked from require",
        export: PART,
        load: "const { up } = require(\"./m\");",
        call: "up",
    },
    Form {
        name: "renamed when picked from require",
        export: PART,
        load: "const { up: big } = require(\"./m\");",
        call: "big",
    },
    Form {
        name: "member of the required module",
        export: PART,
        load: "const fn = require(\"./m\");",
        call: "fn.up",
    },
    Form {
        name: "required whole",
        export: WHOLE,
        load: "const up = require(\"./m\");",
        call: "up",
    },
    Form {
        name: "required whole under another name",
        export: WHOLE,
        load: "const big = require(\"./m\");",
        call: "big",
    },
    Form {
        name: "TypeScript namespace",
        export: ("export namespace fn {\nexport ", "}\n"),
        load: "import { fn } from \"./m\";",
        call: "fn.up",
    },
];

/// The class of the edited line; `@` in `tests` stands for the call.
fn class_of(edit: &Edit, form: &Form, tests: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-required-whole-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let (before, after) = form.export;
    let (path, typed) = if after.starts_with("module") {
        ("src/m.js", "")
    } else {
        ("src/m.ts", ": any")
    };
    let source = format!("{before}function up(s{typed}) {{\n{}}}\n{after}", edit.body);
    let line = source
        .lines()
        .position(|line| line.contains("@@"))
        .ok_or("the source has no edited line")?;
    let text = source.lines().nth(line).ok_or("no edited line")?;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, path, &source.replace("@@", edit.new))?;
    write_file(
        root,
        "src/m.test.ts",
        &format!(
            "import {{ expect, it }} from \"vitest\";\n{}\n{}",
            form.load,
            tests.replace('@', form.call)
        ),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{at} +{at} @@\n-{}\n+{}\n",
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
    // Fixture construction: the edited line has one finding, and the test
    // relates to it.
    let Some([finding]) = report["findings"].as_array().map(Vec::as_slice) else {
        return Err(format!("expected one finding: {report}"));
    };
    if finding["probe"]["line"] != line + 1 {
        return Err(format!("unexpected finding: {finding}"));
    }
    if finding["related_tests"]
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        return Err(format!("no related test: {finding}"));
    }
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class: {finding}"))
}

fn check(rows: &[(&Edit, &str, &str)], skip: impl Fn(&Form, &Edit) -> bool) -> Result<(), String> {
    let mut misses = Vec::new();
    for form in &FORMS {
        for &(edit, tests, expected) in rows {
            if skip(form, edit) {
                continue;
            }
            match class_of(edit, form, tests) {
                Ok(class) if class == expected => {}
                Ok(class) => misses.push(format!(
                    "{}, {} to {}: expected {expected}, got {class}",
                    form.name, edit.old, edit.new
                )),
                Err(error) => misses.push(format!("{}: {error}", form.name)),
            }
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}

/// `up("12")` is `"12"` on both versions.
#[test]
fn an_input_that_gives_the_same_result_on_both_versions_is_no_credit() -> Result<(), String> {
    check(
        &[
            (
                &LINE,
                "it(\"t\", () => {\n  expect(@(\"12\")).toBe(\"12\");\n});\n",
                "weakly_exposed",
            ),
            (
                &BRANCH,
                "it(\"t\", () => {\n  expect(@(9)).toBe(\"big\");\n});\n",
                "weakly_exposed",
            ),
            (
                &CONSTANT,
                "it(\"t\", () => {\n  expect(@(7)).toBe(0);\n});\n",
                "weakly_exposed",
            ),
        ],
        |_, _| false,
    )
}

#[test]
fn an_input_that_separates_the_versions_keeps_its_credit() -> Result<(), String> {
    check(
        &[
            (
                &LINE,
                "it(\"t\", () => {\n  expect(@(\"aB\")).toBe(\"AB\");\n});\n",
                "exposed",
            ),
            (
                &BRANCH,
                "it(\"t\", () => {\n  expect(@(5)).toBe(\"big\");\n});\n",
                "exposed",
            ),
            (
                &CONSTANT,
                "it(\"t\", () => {\n  expect(@(200)).toBe(600);\n});\n",
                "exposed",
            ),
        ],
        // A local of a function in a TypeScript namespace is not followed.
        |form, edit| form.name == "TypeScript namespace" && edit.old == CONSTANT.old,
    )
}

/// Another use of the function in the file can notice the edit, so the
/// assertion that cannot does not take the credit away.
#[test]
fn another_use_that_can_notice_the_edit_keeps_the_credit() -> Result<(), String> {
    check(
        &[
            (
                &LINE,
                "const same = (a: string, b: string) => expect(@(a)).toBe(b);\nit(\"t\", () => {\n  expect(@(\"12\")).toBe(\"12\");\n  same(\"aB\", \"AB\");\n});\n",
                "exposed",
            ),
            (
                &LINE,
                "it(\"t\", () => {\n  expect(@(\"12\")).toBe(\"12\");\n});\nit(\"u\", () => {\n  expect(@(\"aB\")).toBe(\"AB\");\n});\n",
                "exposed",
            ),
            (
                &LINE,
                "const g = @;\nit(\"t\", () => {\n  expect(@(\"12\")).toBe(\"12\");\n  expect(g(\"aB\")).toBe(\"AB\");\n});\n",
                "exposed",
            ),
            (
                &LINE,
                "it(\"t\", () => {\n  expect(@(\"12\")).toBe(\"12\");\n  if (@(\"aB\") !== \"AB\") throw new Error(\"no\");\n});\n",
                "exposed",
            ),
        ],
        |_, _| false,
    )
}

/// #22766: an assertion that cannot see the function decides nothing, and
/// one that can keeps the credit.
#[test]
fn an_unrelated_assertion_in_the_test_brings_no_credit() -> Result<(), String> {
    let form = Form {
        name: "two functions",
        export: (
            "export const low = (s: string) => s;\nexport const len = (s: string) => up(s).length;\nexport ",
            "",
        ),
        load: "import { len, low, up } from \"./m\";",
        call: "up",
    };
    let same = "expect(up(\"12\")).toBe(\"12\");";
    let mut misses = Vec::new();
    for (outside, inside, expected) in [
        ("", "expect(low(\"x\")).toBe(\"x\");", "weakly_exposed"),
        ("", "expect(1 + 1).toBe(2);", "weakly_exposed"),
        ("", "expect(Math.max(1, 2)).toBe(2);", "weakly_exposed"),
        (
            "",
            "const o = [1, 2];\n  expect(o).toEqual([1, 2]);",
            "weakly_exposed",
        ),
        (
            "const next = (n: number) => n + 1;\n",
            "expect(next(1)).toBe(2);",
            "weakly_exposed",
        ),
        // Each of these fails on the old version.
        (
            "",
            "const o = { r: up(\"aB\") };\n  expect(o.r).toBe(\"AB\");",
            "exposed",
        ),
        (
            "",
            "const r = up(\"aB\");\n  const t = r;\n  expect(t).toBe(\"AB\");",
            "exposed",
        ),
        (
            "const wrap = (s: string) => up(s);\n",
            "expect(wrap(\"aB\")).toBe(\"AB\");",
            "exposed",
        ),
        ("", "expect([\"aB\"].map(up)).toEqual([\"AB\"]);", "exposed"),
        (
            "import * as m from \"./m\";\nconst key = \"u\" + \"p\";\n",
            "expect((m as any)[key](\"aB\")).toBe(\"AB\");",
            "exposed",
        ),
        // A caller of the function: what it checks was not read.
        ("", "expect(len(\"aB\")).toBe(2);", "exposed"),
    ] {
        for body in [format!("{inside}\n  {same}"), format!("{same}\n  {inside}")] {
            let tests = format!("{outside}it(\"t\", () => {{\n  {body}\n}});\n");
            match class_of(&LINE, &form, &tests) {
                Ok(class) if class == expected => {}
                Ok(class) => misses.push(format!("{body}: expected {expected}, got {class}")),
                Err(error) => misses.push(format!("{body}: {error}")),
            }
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}
