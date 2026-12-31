//! An exact assertion that reads the owner's result through a part read, a
//! rounding or a clamp (#20317).
//!
//! `expect(Math.round(tax(10))).toBe(2)` names the owner call, but `tax(10)`
//! is `2` before the edit and `2.1` after it, and both round to `2`. Such an
//! assertion passes on both versions and earns no exact credit. A read that
//! differs keeps its credit, and so does anything the evaluator cannot read.
//! Every case runs `ripr check`, the production path.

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

/// One owner `f(<param>)` whose one-line return moves `old` to `new`.
struct Owner {
    param: &'static str,
    old: &'static str,
    new: &'static str,
}

/// `name + "!"` to `name + "?"`.
const GREET: Owner = Owner {
    param: "name: string",
    old: "name + \"!\"",
    new: "name + \"?\"",
};
/// `amount * 0.2` to `amount * 0.21`.
const TAX: Owner = Owner {
    param: "amount: number",
    old: "amount * 0.2",
    new: "amount * 0.21",
};
/// `x + 3` to `x + 4`.
const FEE: Owner = Owner {
    param: "x: number",
    old: "x + 3",
    new: "x + 4",
};

/// The class of the finding on the changed return when the Vitest file's
/// test body is `body`.
fn class_of(owner: &Owner, body: &str) -> Result<String, String> {
    class_with_setup(owner, "", body)
}

/// [`class_of`] with `setup` at the top level of the test file.
fn class_with_setup(owner: &Owner, setup: &str, body: &str) -> Result<String, String> {
    class_with_files(owner, setup, body, &[])
}

/// [`class_with_setup`] with more files beside the owner's module.
fn class_with_files(
    owner: &Owner,
    setup: &str,
    body: &str,
    files: &[(&str, &str)],
) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-projected-read-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let Owner { param, old, new } = owner;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "src/m.ts",
        &format!("export function f({param}) {{\n  return {new};\n}}\n"),
    )?;
    write_file(
        root,
        "src/m.test.ts",
        &format!(
            "import {{ expect, it }} from \"vitest\";\nimport {{ f }} from \"./m\";\nimport * as ns from \"./m\";\n{setup}\nit(\"c\", () => {{\n  {body}\n}});\n"
        ),
    )?;
    for (path, contents) in files {
        write_file(root, path, contents)?;
    }
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,3 +1,3 @@\n export function f({param}) {{\n-  return {old};\n+  return {new};\n }}\n"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{body}: run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{body}: ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{body}: check output is not JSON ({error})"))?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{body}: missing findings"))?;
    // Fixture construction: one finding, on the changed return, related to
    // the test file.
    let [finding] = findings.as_slice() else {
        return Err(format!("{body}: expected one finding: {report}"));
    };
    if finding["probe"]["line"] != 2 || !finding.to_string().contains("src/m.test.ts") {
        return Err(format!("{body}: unexpected finding: {finding}"));
    }
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("{body}: no class"))
}

fn assert_class(owner: &Owner, bodies: &[&str], expected: &str) -> Result<(), String> {
    let misses: Vec<String> = bodies
        .iter()
        .filter_map(|body| match class_of(owner, body) {
            Ok(class) if class == expected => None,
            Ok(class) => Some(format!("{body}: expected {expected}, got {class}")),
            Err(error) => Some(error),
        })
        .collect();
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}

/// Every row passes under Vitest before and after the edit.
#[test]
fn a_read_that_is_the_same_on_both_versions_earns_no_exact_credit() -> Result<(), String> {
    assert_class(
        &GREET,
        &[
            r#"expect(f("a b").split(" ")[0]).toBe("a");"#,
            r#"expect(f("a").slice(0, 1)).toBe("a");"#,
            r#"expect(f("a")[0]).toBe("a");"#,
            r#"expect(f("a").at(0)).toBe("a");"#,
            r#"expect(f("a").charAt(0)).toBe("a");"#,
            r#"expect(f("ab").substring(0, 2)).toBe("ab");"#,
            r#"expect(f("a").length).toBe(2);"#,
            r#"expect([...f("a")][0]).toBe("a");"#,
            r#"expect(f("a").charCodeAt(0)).toBe(97);"#,
            r#"expect(f("a").indexOf("a")).toBe(0);"#,
            r#"expect(parseInt(f("12"), 10)).toBe(12);"#,
            r#"expect(ns.f("a").slice(0, 1)).toBe("a");"#,
        ],
        "weakly_exposed",
    )?;
    assert_class(
        &TAX,
        &[
            "expect(Math.round(f(10))).toBe(2);",
            "expect(Math.floor(f(10))).toBe(2);",
            "expect(Math.trunc(f(10))).toBe(2);",
            r#"expect(f(10).toFixed(0)).toBe("2");"#,
            "expect(f(10) | 0).toBe(2);",
            "expect(~~f(10)).toBe(2);",
            "expect(Math.min(f(10), 1)).toBe(1);",
            // The result held in a local.
            "const cents = Math.round(f(10));\n  expect(cents).toBe(2);",
            // A second assertion whose call returns the same value on both.
            "expect(Math.round(f(10))).toBe(2);\n  expect(Math.round(f(0))).toBe(0);",
        ],
        "weakly_exposed",
    )?;
    assert_class(
        &FEE,
        &[
            "expect(Math.max(f(1), 50)).toBe(50);",
            "expect(f(1) >> 4).toBe(0);",
            "expect(f(1) * 0).toBe(0);",
            "expect(f(1) - f(1)).toBe(0);",
        ],
        "weakly_exposed",
    )
}

/// Every row passes under Vitest before the edit and fails after it.
#[test]
fn a_read_that_differs_keeps_its_credit() -> Result<(), String> {
    assert_class(
        &GREET,
        &[
            r#"expect(f("a")).toBe("a!");"#,
            r#"expect(f("a").slice(1)).toBe("!");"#,
            r#"expect(f("a")[1]).toBe("!");"#,
            r#"expect(f("a").at(-1)).toBe("!");"#,
            r#"expect(f("a b").split(" ")[1]).toBe("b!");"#,
        ],
        "exposed",
    )?;
    assert_class(
        &TAX,
        &[
            "expect(f(10)).toBe(2);",
            "expect(Math.round(f(250))).toBe(50);",
            r#"expect(f(10).toFixed(2)).toBe("2.00");"#,
            "expect(Math.round(f(10) * 100)).toBe(200);",
            // One assertion hides the change and another sees it.
            "expect(Math.round(f(10))).toBe(2);\n  expect(f(10)).toBe(2);",
            // So does a weaker assertion that fails after the edit.
            "expect(Math.round(f(10))).toBe(2);\n  expect(f(10)).toBeLessThan(2.05);",
            "expect(Math.round(f(10))).toBe(2);\n  expect(2.05).toBeGreaterThan(f(10));",
        ],
        "exposed",
    )?;
    assert_class(&FEE, &["expect(Math.max(f(1), 2)).toBe(4);"], "exposed")
}

/// The rule only withdraws on proof: an expression it cannot evaluate keeps
/// the reading the finding had before this rule.
#[test]
fn an_assertion_this_rule_cannot_read_keeps_the_reading() -> Result<(), String> {
    assert_class(
        &TAX,
        &[
            // A test that binds `Math` may read something else.
            "const Math = { round: (n: number) => n };\n  expect(Math.round(f(10))).toBe(2);",
            // So does one that replaces a member of it.
            "Math.round = (n) => n;\n  expect(Math.round(f(10))).toBe(2);",
            "vi.spyOn(Math, \"round\").mockImplementation((n) => n);\n  expect(Math.round(f(10))).toBe(2);",
            // A `toFixed` tie is not read.
            r#"expect((f(10) + 0.4).toFixed(0)).toBe("2");"#,
        ],
        "exposed",
    )
}

/// The argument may be a name: running both versions reads it.
#[test]
fn a_named_argument_is_read() -> Result<(), String> {
    let body = "const n = 10;\n  expect(Math.round(f(n))).toBe(2);";
    assert_class(&TAX, &[body], "weakly_exposed")
}

/// The same for a global the test file binds or replaces outside the test.
#[test]
fn a_global_the_test_file_replaces_keeps_the_reading() -> Result<(), String> {
    let round = "expect(Math.round(f(10))).toBe(2);";
    for (setup, body, expected) in [
        ("const Math = { round: (n) => n };", round, "exposed"),
        (
            "beforeEach(() => { Math.round = (n) => n; });",
            round,
            "exposed",
        ),
        (
            "beforeEach(() => { vi.spyOn(Math, \"round\").mockImplementation((n) => n); });",
            round,
            "exposed",
        ),
        (
            "vi.stubGlobal(\"Math\", { round: (n) => n });",
            round,
            "exposed",
        ),
        // A read of another member replaces nothing.
        ("const half = Math.PI / 2;", round, "weakly_exposed"),
        // A replaced global the assertion does not read.
        (
            "const Math = { round: (n) => n };",
            "expect(f(10) | 0).toBe(2);",
            "weakly_exposed",
        ),
    ] {
        let class = class_with_setup(&TAX, setup, body)?;
        if class != expected {
            return Err(format!(
                "{setup} / {body}: expected {expected}, got {class}"
            ));
        }
    }
    let digits = "expect(parseInt(f(\"12\"))).toBe(12);";
    for (setup, expected) in [
        ("function parseInt(s) { return s; }", "exposed"),
        ("", "weakly_exposed"),
    ] {
        let class = class_with_setup(&GREET, setup, digits)?;
        if class != expected {
            return Err(format!(
                "{setup} / {digits}: expected {expected}, got {class}"
            ));
        }
    }
    Ok(())
}

/// A second check that reaches the owner through anything but its own
/// assertion fails on one version, so the hidden read beside it withdraws
/// nothing. The last two rows are controls: only the owner's name counts.
#[test]
fn a_mention_no_assertion_reads_keeps_the_reading() -> Result<(), String> {
    let round = "expect(Math.round(f(10))).toBe(2);";
    let mut misses = Vec::new();
    for (setup, rest, expected) in [
        (
            "const chk = (a, b) => expect(f(a)).toBe(b);",
            "chk(10, 2.1);",
            "exposed",
        ),
        (
            "const go = (a) => f(a);",
            "expect(go(10)).toBe(2.1);",
            "exposed",
        ),
        (
            "let r;\nbeforeEach(() => { r = f(10); });",
            "expect(r).toBe(2.1);",
            "exposed",
        ),
        ("", "expect([10].map(f)).toEqual([2.1]);", "exposed"),
        ("", "if (f(10) !== 2.1) throw new Error(\"x\");", "exposed"),
        ("const g = f;", "expect(g(10)).toBe(2.1);", "exposed"),
        ("const go = (a) => a;", "", "weakly_exposed"),
        (
            "// f is the tax\nconst note = \"f of 10\";",
            "",
            "weakly_exposed",
        ),
    ] {
        let setup = format!("{setup}\nit(\"d\", () => {{ {rest} }});");
        let class = class_with_setup(&TAX, &setup, round)?;
        if class != expected {
            misses.push(format!("{setup}: expected {expected}, got {class}"));
        }
    }
    // The caller in a helper of the tests.
    let go = "import { f } from \"../../src/m\";\nexport const go = (a: number) => f(a);\n";
    let class = class_with_files(&TAX, "", round, &[("test/helpers/h.ts", go)])?;
    if class != "exposed" {
        misses.push(format!("helper: expected exposed, got {class}"));
    }
    // No test runs the caller in another source.
    let total = "import { f } from \"./m\";\nexport const total = (a: number) => f(a);\n";
    let class = class_with_files(&TAX, "", round, &[("src/total.ts", total)])?;
    if class != "weakly_exposed" {
        misses.push(format!("caller: expected weakly_exposed, got {class}"));
    }
    let barrel = [("src/index.ts", "export { f } from \"./m\";\n")];
    let class = class_with_files(&TAX, "", round, &barrel)?;
    if class != "weakly_exposed" {
        misses.push(format!("barrel: expected weakly_exposed, got {class}"));
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}
