//! An assertion on another member of the changed object (#20426).
//!
//! With `export const api = { add(..) {..}, sub(..) {..} }` an edit inside `add`
//! belongs to `api`, but `expect(api.sub(3, 2)).toBe(1)` runs none of it. The
//! assertion earns no credit when `sub` shares nothing with `add`. A member that
//! calls the changed one, reads what it writes, or uses the same helper keeps
//! the reading. Every case runs `ripr check`, the production path.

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
/// `test`.
fn class_of(edit: &Edit, test: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-object-sibling-member-{}-{}",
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

/// `add` of an object with method members.
const METHODS: Edit = Edit {
    source: r#"export const api = {
  add(a: number, b: number) {
    return @@;
  },
  sub(a: number, b: number) {
    return a - b;
  },
  name: 'x',
};
"#,
    old: "a + b",
    new: "a + b + 1",
};

/// The same with arrow functions.
const ARROWS: Edit = Edit {
    source: r#"export const api = {
  add: (a: number, b: number) => {
    return @@;
  },
  sub: (a: number, b: number) => {
    return a - b;
  },
  name: 'x',
};
"#,
    old: "a + b",
    new: "a + b + 1",
};

/// The same with function expressions.
const FUNCTIONS: Edit = Edit {
    source: r#"export const api = {
  add: function (a: number, b: number) {
    return @@;
  },
  sub: function (a: number, b: number) {
    return a - b;
  },
  name: 'x',
};
"#,
    old: "a + b",
    new: "a + b + 1",
};

/// The same inside `Object.freeze`.
const FROZEN: Edit = Edit {
    source: r#"export const api = Object.freeze({
  add(a: number, b: number) {
    return @@;
  },
  sub(a: number, b: number) {
    return a - b;
  },
  name: 'x',
});
"#,
    old: "a + b",
    new: "a + b + 1",
};

/// A plain value.
const VALUE: Edit = Edit {
    source: r#"export const api = {
  a: 1,
  b: @@,
};
"#,
    old: "2",
    new: "3",
};

/// A member of a nested object.
const NESTED: Edit = Edit {
    source: r#"export const api = {
  x: {
    add(a: number) {
      return @@;
    },
    sub(a: number) {
      return a - 1;
    },
  },
};
"#,
    old: "a + 1",
    new: "a + 2",
};

/// `sub` calls `api.add`.
const CALLS_BY_NAME: Edit = Edit {
    source: r#"export const api = {
  add(a: number, b: number) {
    return @@;
  },
  sub(a: number, b: number) {
    return api.add(a, -b);
  },
  name: 'x',
};
"#,
    old: "a + b",
    new: "a + b + 1",
};

/// `sub` calls `this.add`.
const CALLS_THIS: Edit = Edit {
    source: r#"export const api = {
  add(a: number, b: number) {
    return @@;
  },
  sub(a: number, b: number) {
    return this.add(a, -b);
  },
  name: 'x',
};
"#,
    old: "a + b",
    new: "a + b + 1",
};

/// `sub` calls `api.add` through a function.
const CALLS_HELPER: Edit = Edit {
    source: r#"export const api = {
  add(a: number, b: number) {
    return @@;
  },
  sub(a: number, b: number) {
    return viaAdd(a, -b);
  },
  name: 'x',
};
function viaAdd(a: number, b: number) { return api.add(a, b); }
"#,
    old: "a + b",
    new: "a + b + 1",
};

/// `add` writes a variable that `get` reads.
const COUNTER: Edit = Edit {
    source: r#"let n = 0;
export const api = {
  add(a: number) {
    @@;
  },
  get() {
    return n;
  },
};
"#,
    old: "n += a",
    new: "n += a + 1",
};

/// `add` writes a field of the object.
const FIELD: Edit = Edit {
    source: r#"export const api = {
  n: 0,
  add(a: number) {
    @@;
  },
};
"#,
    old: "this.n += a",
    new: "this.n += a + 1",
};

/// `sub` reads a changed getter.
const GETTER: Edit = Edit {
    source: r#"export const api = {
  get off() {
    return @@;
  },
  sub(a: number, b: number) {
    return a - b + this.off;
  },
};
"#,
    old: "0",
    new: "1",
};

/// A Vitest file with `rest` below its imports.
fn file(rest: &str) -> String {
    format!("import {{ expect, it }} from \"vitest\";\n{rest}")
}

/// #20426: the asserted member shares nothing with the changed one.
#[test]
fn a_member_the_change_does_not_reach_earns_no_exact_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "a method",
                &METHODS,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api.sub(3, 2)).toBe(1); });
"#,
                ),
            ),
            (
                "an arrow function",
                &ARROWS,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api.sub(3, 2)).toBe(1); });
"#,
                ),
            ),
            (
                "a function expression",
                &FUNCTIONS,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api.sub(3, 2)).toBe(1); });
"#,
                ),
            ),
            (
                "a plain field",
                &METHODS,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api.name).toBe("x"); });
"#,
                ),
            ),
            (
                "an import alias",
                &METHODS,
                file(
                    r#"import { api as z } from "./m";
it("c", () => { expect(z.sub(3, 2)).toBe(1); });
"#,
                ),
            ),
            (
                "a namespace import",
                &METHODS,
                file(
                    r#"import * as m from "./m";
it("c", () => { expect(m.api.sub(3, 2)).toBe(1); });
"#,
                ),
            ),
            (
                "a quoted member",
                &METHODS,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api["sub"](3, 2)).toBe(1); });
"#,
                ),
            ),
            (
                "a result local",
                &METHODS,
                file(
                    r#"import { api } from "./m";
it("c", () => { const v = api.sub(3, 2); expect(v).toBe(1); });
"#,
                ),
            ),
            (
                "the changed member called and not asserted",
                &METHODS,
                file(
                    r#"import { api } from "./m";
it("c", () => { api.add(1, 2); expect(api.sub(3, 2)).toBe(1); });
"#,
                ),
            ),
            (
                "a frozen object",
                &FROZEN,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api.sub(3, 2)).toBe(1); });
"#,
                ),
            ),
            (
                "a value beside a value",
                &VALUE,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api.a).toBe(1); });
"#,
                ),
            ),
            (
                "a nested object",
                &NESTED,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api.x.sub(3)).toBe(2); });
"#,
                ),
            ),
        ],
        "weakly_exposed",
    )
}

/// The changed member itself, and members that depend on it.
#[test]
fn a_member_the_change_can_reach_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "the changed method",
                &METHODS,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api.add(1, 2)).toBe(3); });
"#,
                ),
            ),
            (
                "both methods",
                &METHODS,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api.sub(3, 2)).toBe(1);expect(api.add(1, 2)).toBe(3); });
"#,
                ),
            ),
            (
                "the changed method, quoted",
                &METHODS,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api["add"](1, 2)).toBe(3); });
"#,
                ),
            ),
            (
                "the whole object",
                &VALUE,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api).toEqual({ a: 1, b: 2 }); });
"#,
                ),
            ),
            (
                "the changed nested method",
                &NESTED,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api.x.add(3)).toBe(4); });
"#,
                ),
            ),
            (
                "a call by name",
                &CALLS_BY_NAME,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api.sub(3, 2)).toBe(1); });
"#,
                ),
            ),
            (
                "a call through this",
                &CALLS_THIS,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api.sub(3, 2)).toBe(1); });
"#,
                ),
            ),
            (
                "a call through a helper",
                &CALLS_HELPER,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api.sub(3, 2)).toBe(1); });
"#,
                ),
            ),
            (
                "a getter",
                &GETTER,
                file(
                    r#"import { api } from "./m";
it("c", () => { expect(api.sub(3, 2)).toBe(1); });
"#,
                ),
            ),
        ],
        "exposed",
    )
}
