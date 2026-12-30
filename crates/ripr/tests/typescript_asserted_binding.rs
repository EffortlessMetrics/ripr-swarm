//! What an asserted name is bound to decides whether the assertion can fail
//! (#20322, #20323).
//!
//! `const first = fee(1); const second = fee(1); expect(second).toBe(first)`
//! compares two results of the same call, and `const v = fee(10);
//! for (const v of [2]) { expect(v).toBe(2) }` reads the loop variable. Both
//! pass on every version of `fee`. An expected side written with literals, a
//! comparison that also has one, and a name whose nearest declaration holds the
//! result keep their credit. Every case runs `ripr check`, the production path.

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
struct Edit<'a> {
    source: &'a str,
    old: &'a str,
    new: &'a str,
}

/// The class of the one finding on the edited line when `src/m.test.ts` is
/// `test`.
fn class_of(edit: &Edit<'_>, test: &str) -> Result<String, String> {
    class_beside(edit, test, &[])
}

/// [`class_of`] in a project that holds `files` as well.
fn class_beside(edit: &Edit<'_>, test: &str, files: &[(&str, &str)]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-asserted-binding-{}-{}",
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
    for (path, contents) in files {
        write_file(root, path, contents)?;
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
fn assert_class(cases: &[(&str, &Edit<'_>, String)], expected: &str) -> Result<(), String> {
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

/// `x + 3` to `x + 4`.
const FEE: Edit<'static> = Edit {
    source: r#"export function fee(x: number): number {
  return @@;
}
"#,
    old: "x + 3",
    new: "x + 4",
};

/// An owner that returns a stored object stops storing it.
const CACHED: Edit<'static> = Edit {
    source: r#"const cache: any = {};
export function fee(x: number): any {
  return @@;
}
"#,
    old: "(cache[x] ??= { x })",
    new: "{ x }",
};

/// A Vitest file that imports the owner.
fn file(rest: &str) -> String {
    format!(
        "import {{ beforeEach, describe, expect, it }} from \"vitest\";\nimport {{ fee }} from \"./m\";\n{rest}"
    )
}

/// #20322: both sides are the same call of the changed function.
#[test]
fn an_expected_side_with_the_same_owner_call_earns_no_exact_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "two locals",
                &FEE,
                file(
                    r#"it("c", () => {
  const first = fee(1);
  const second = fee(1);
  expect(second).toBe(first);
});
"#,
                ),
            ),
            (
                "two locals, toEqual",
                &FEE,
                file(
                    r#"it("c", () => {
  const first = fee(1);
  const second = fee(1);
  expect(second).toEqual(first);
});
"#,
                ),
            ),
            (
                "a local",
                &FEE,
                file(
                    r#"it("c", () => {
  const want = fee(1);
  expect(fee(1)).toBe(want);
});
"#,
                ),
            ),
            (
                "a mapped list",
                &FEE,
                file(
                    r#"it("c", () => {
  const want = [1, 2].map((x) => fee(x));
  expect([fee(1), fee(2)]).toEqual(want);
});
"#,
                ),
            ),
            (
                "a helper",
                &FEE,
                file(
                    r#"function expected(x: number) { return fee(x); }
it("c", () => {
  expect(fee(1)).toBe(expected(1));
});
"#,
                ),
            ),
            (
                "a helper against a local",
                &FEE,
                file(
                    r#"function expected(x: number) { return fee(x); }
it("c", () => {
  const got = fee(1);
  expect(got).toBe(expected(1));
});
"#,
                ),
            ),
            (
                "a hook variable",
                &FEE,
                file(
                    r#"let want: number;
beforeEach(() => { want = fee(1); });
it("c", () => {
  expect(fee(1)).toBe(want);
});
"#,
                ),
            ),
            (
                "a module constant",
                &FEE,
                file(
                    r#"const WANT = fee(1);
it("c", () => {
  expect(fee(1)).toBe(WANT);
});
"#,
                ),
            ),
            (
                "a constant of the group",
                &FEE,
                file(
                    r#"describe("fee", () => {
  const want = fee(1);
  it("c", () => {
    expect(fee(1)).toBe(want);
  });
});
"#,
                ),
            ),
            (
                "two hops",
                &FEE,
                file(
                    r#"it("c", () => {
  const a = fee(1);
  const want = a;
  expect(fee(1)).toBe(want);
});
"#,
                ),
            ),
            (
                "rows that call the owner",
                &FEE,
                file(
                    r#"const cases = [1, 2, 3].map((x) => [x, fee(x)]);
it.each(cases)("c %i", (x, want) => {
  expect(fee(x)).toBe(want);
});
"#,
                ),
            ),
            (
                "node:assert",
                &FEE,
                r#"import test from "node:test";
import assert from "node:assert/strict";
import { fee } from "./m";
test("c", () => {
  const first = fee(1);
  const second = fee(1);
  assert.strictEqual(second, first);
});
"#
                .to_string(),
            ),
        ],
        "weakly_exposed",
    )
}

/// An expected value the test wrote, and an owner that is not a function of its
/// arguments: comparing two of its results is a real check.
#[test]
fn an_expected_side_the_edit_does_not_move_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "a literal",
                &FEE,
                file(
                    r#"it("c", () => {
  const first = fee(1);
  expect(first).toBe(4);
});
"#,
                ),
            ),
            (
                "a local that holds a literal",
                &FEE,
                file(
                    r#"it("c", () => {
  const want = 4;
  expect(fee(1)).toBe(want);
});
"#,
                ),
            ),
            (
                "one comparison with a literal",
                &FEE,
                file(
                    r#"it("c", () => {
  const first = fee(1);
  const second = fee(1);
  expect(second).toBe(first);
  expect(first).toBe(4);
});
"#,
                ),
            ),
            (
                "a stored object",
                &CACHED,
                file(
                    r#"it("c", () => {
  const a = fee(1);
  const b = fee(1);
  expect(b).toBe(a);
});
"#,
                ),
            ),
        ],
        "exposed",
    )
}

/// #20323: the asserted name is not the one that holds the result.
#[test]
fn an_asserted_name_with_a_nearer_written_value_earns_no_exact_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "a for..of variable",
                &FEE,
                file(
                    r#"it("c", () => {
  const v = fee(10);
  for (const v of [2]) {
    expect(v).toBe(2);
  }
});
"#,
                ),
            ),
            (
                "a block",
                &FEE,
                file(
                    r#"it("c", () => {
  const v = fee(10);
  {
    const v = 2;
    expect(v).toBe(2);
  }
});
"#,
                ),
            ),
            (
                "a for variable",
                &FEE,
                file(
                    r#"it("c", () => {
  const v = fee(10);
  for (let v = 2; v < 3; v++) {
    expect(v).toBe(2);
  }
});
"#,
                ),
            ),
            (
                "an if body",
                &FEE,
                file(
                    r#"it("c", () => {
  const v = fee(10);
  if (true) {
    let v = 2;
    expect(v).toBe(2);
  }
});
"#,
                ),
            ),
            (
                "a destructured name",
                &FEE,
                file(
                    r#"it("c", () => {
  const v = fee(10);
  {
    const { v } = { v: 2 };
    expect(v).toBe(2);
  }
});
"#,
                ),
            ),
            (
                "a callback parameter",
                &FEE,
                file(
                    r#"it("c", () => {
  const v = fee(10);
  [2].forEach((v) => {
    expect(v).toBe(2);
  });
});
"#,
                ),
            ),
        ],
        "weakly_exposed",
    )
}

/// The same two declarations with the result in the nearer one, or an assertion
/// outside the nearer scope.
#[test]
fn the_nearest_declaration_that_holds_the_result_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &[
            (
                "an inner result",
                &FEE,
                file(
                    r#"it("c", () => {
  const v = 2;
  {
    const v = fee(10);
    expect(v).toBe(13);
  }
});
"#,
                ),
            ),
            (
                "after the loop",
                &FEE,
                file(
                    r#"it("c", () => {
  const v = fee(10);
  for (const v of [2]) { void v; }
  expect(v).toBe(13);
});
"#,
                ),
            ),
        ],
        "exposed",
    )
}

/// What else the test files do with the owner decides whether the credit may
/// go: a row reads `exposed` exactly when its tests fail on the new version.
/// Each row was run with Vitest on both.
#[test]
fn credit_goes_only_when_no_other_use_may_notice_the_edit() -> Result<(), String> {
    let rows: Value = serde_json::from_str(include_str!("data/typescript_asserted_binding.json"))
        .map_err(|error| format!("rows are not JSON: {error}"))?;
    let rows = rows.as_array().ok_or("rows are not a list")?;
    if rows.len() < 20 {
        return Err(format!("only {} rows", rows.len()));
    }
    let mut misses = Vec::new();
    for row in rows {
        let text = |key: &str| {
            row[key]
                .as_str()
                .ok_or_else(|| format!("no {key} in {row}"))
        };
        let edit = Edit {
            source: text("source")?,
            old: text("old")?,
            new: text("new")?,
        };
        let files: Vec<(&str, &str)> = row["files"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(path, contents)| Some((path.as_str(), contents.as_str()?)))
            .collect();
        let (name, expected) = (text("name")?, text("class")?);
        match class_beside(&edit, text("test")?, &files) {
            Ok(class) if class == expected => {}
            Ok(class) => misses.push(format!("{name}: expected {expected}, got {class}")),
            Err(error) => misses.push(format!("{name}: {error}")),
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}

/// Ten lines whose values hold a billion literals once every name in them is
/// followed, and thousands of names that each hold the one before. The reader
/// stops at its limit, and the finding keeps the reading it has without this
/// rule.
#[test]
fn names_that_grow_with_every_line_end_the_reading() -> Result<(), String> {
    let grown = |first: &str, line: &dyn Fn(usize) -> String| -> String {
        (1..10).fold(format!("{first}\n"), |text, at| text + &line(at) + "\n")
    };
    let ten = |item: String| vec![item; 10].join(", ");
    let arrays = grown("const a0 = 1;", &|at| {
        format!("const a{at} = [{}];", ten(format!("a{}", at - 1)))
    });
    let helpers = grown("const h0 = () => 1;", &|at| {
        format!("const h{at} = () => [{}];", ten(format!("h{}()", at - 1)))
    });
    let same_call =
        "it(\"s\", () => { const first = fee(1); fee(2); expect(fee(1)).toBe(first); });\n";
    let cases = [
        (
            "arrays of arrays",
            format!("{arrays}it(\"l\", () => {{ expect(fee(1)).toEqual(a9); }});\n{same_call}"),
        ),
        (
            "helpers that call helpers",
            format!("{helpers}it(\"l\", () => {{ expect(fee(1)).toEqual(h9()); }});\n{same_call}"),
        ),
        (
            "an argument",
            format!("{arrays}it(\"l\", () => {{ fee(a9 as any); }});\n{same_call}"),
        ),
        (
            "a helper that holds the call",
            format!(
                "{helpers}const held = () => [fee(3), h9()];\nit(\"l\", () => {{ held(); }});\n{same_call}"
            ),
        ),
        (
            "a nearer declaration",
            format!(
                "{arrays}it(\"l\", () => {{ const v = fee(1); {{ const v = a9; expect(v).toEqual(a9); }} }});\n"
            ),
        ),
        (
            "a long chain of names",
            format!(
                "it(\"s\", () => {{ const c0 = fee(1);\n{}expect(fee(1)).toBe(c0); }});\n",
                (1..30_000)
                    .map(|at| format!("const c{at} = c{};\n", at - 1))
                    .collect::<String>()
            ),
        ),
    ];
    let (send, receive) = std::sync::mpsc::channel();
    let expected = cases.len();
    for (name, rest) in cases {
        let send = send.clone();
        std::thread::spawn(move || {
            let _ = send.send((name, class_of(&FEE, &file(&rest))));
        });
    }
    let mut classes = std::collections::BTreeMap::new();
    while classes.len() < expected {
        let (name, class) = receive
            .recv_timeout(std::time::Duration::from_secs(120))
            .map_err(|error| format!("{error}: only {classes:?} ended"))?;
        classes.insert(name, class?);
    }
    // Without the first test, the comparison of two equal calls is read weak.
    classes.insert("the comparison alone", class_of(&FEE, &file(same_call))?);
    let weak: Vec<&str> = classes
        .iter()
        .filter(|(_, class)| *class != "exposed")
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(weak, ["the comparison alone"]);
    Ok(())
}
