//! An exact assertion on an input for which the old and the changed function
//! return the same value (#18936, #20428, #20429).
//!
//! `expect(pick(5, false)).toBe(false)` runs the changed `x >= 5 && enabled`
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

/// A bound of one `&&` operand, in a one-line arrow function.
const ARROW: Edit = Edit {
    source: r#"export const pick = (x: number, enabled: boolean) => @@;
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

/// A default value for a missing argument.
const FALLBACK: Edit = Edit {
    source: r#"export function f(a?: number) {
  return @@;
}
"#,
    old: "a ?? 7",
    new: "a ?? 8",
};

/// A changed factor.
const FACTOR: Edit = Edit {
    source: r#"export function f(n: number) { return @@; }
"#,
    old: "n * 2",
    new: "n * 3",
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

/// A Vitest file with `rest` below its imports.
fn file(rest: &str) -> String {
    format!("import {{ expect, it }} from \"vitest\";\n{rest}")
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

/// #20429: the omitted option applies, and it decides only above 100.
#[test]
fn an_omitted_default_earns_credit_only_where_it_decides() -> Result<(), String> {
    let test = |n: &str, want: &str| {
        file(&format!(
            "import {{ price }} from \"./m\";\nit(\"c\", () => {{ expect(price({n})).toBe({want}); }});\n"
        ))
    };
    assert_class(&[("limit", &DEFAULT, test("100", "100"))], "weakly_exposed")?;
    assert_class(&[("above", &DEFAULT, test("200", "100"))], "exposed")
}

/// #18936: no tested input makes the edit matter.
#[test]
fn inputs_that_cannot_tell_the_versions_apart_earn_no_exact_credit() -> Result<(), String> {
    assert_class(
        &[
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
                "another factor",
                &FACTOR,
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
