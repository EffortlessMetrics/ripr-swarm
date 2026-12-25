//! RIPR-SPEC-0247 rule 2 / #17991: legacy `assert.equal` / `deepEqual`
//! against a literal passes for a value of another type that coerces to the
//! literal, so it reads exact only for a change that keeps the value's type.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// One seeded change of the owner's return line and the assertion read
/// against it.
struct Case<'a> {
    /// The owner's head line: `function port(env) {` or a typed
    /// `export function port(env: any): number {`.
    head: &'a str,
    old_return: &'a str,
    new_return: &'a str,
    assertion: &'a str,
}

/// What `ripr check` reads for one case.
struct Reading {
    class: String,
    /// The oracle kind of the one related test's row.
    oracle_kind: String,
    /// Whether a `missing` sentence names the loose comparison.
    names_loose_comparison: bool,
}

impl Case<'_> {
    fn typed(&self) -> bool {
        self.head.starts_with("export ")
    }

    fn owner_path(&self) -> &'static str {
        if self.typed() {
            "lib/calc.ts"
        } else {
            "lib/calc.js"
        }
    }

    fn owner_name(&self) -> Result<&str, String> {
        self.head
            .split("function ")
            .nth(1)
            .and_then(|rest| rest.split('(').next())
            .ok_or_else(|| format!("unread owner head: {}", self.head))
    }

    fn owner(&self, name: &str) -> String {
        let tail = if self.typed() {
            String::new()
        } else {
            format!("module.exports = {{ {name} }};\n")
        };
        format!("{}\n  {}\n}}\n{tail}", self.head, self.new_return)
    }

    fn diff(&self, name: &str) -> String {
        let path = self.owner_path();
        let (count, tail) = if self.typed() {
            (3, String::new())
        } else {
            (4, format!(" module.exports = {{ {name} }};\n"))
        };
        format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,{count} +1,{count} @@\n {}\n-  {}\n+  {}\n }}\n{tail}",
            self.head, self.old_return, self.new_return
        )
    }

    fn test_file(&self, name: &str) -> (&'static str, String) {
        if self.typed() {
            (
                "test/calc.test.ts",
                format!(
                    "import test from 'node:test';\nimport assert from 'node:assert';\nimport {{ {name} }} from '../lib/calc';\ntest('t', () => {{\n  {}\n}});\n",
                    self.assertion
                ),
            )
        } else {
            (
                "test/calc.test.js",
                format!(
                    "const test = require('node:test');\nconst assert = require('node:assert');\nconst {{ {name} }} = require('../lib/calc');\ntest('t', () => {{\n  {}\n}});\n",
                    self.assertion
                ),
            )
        }
    }

    fn workspace(&self) -> Result<Workspace, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
        let root = parent.join(format!(
            "ripr-js-loose-literal-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
        let workspace = Workspace(root);
        let root = &workspace.0;
        let name = self.owner_name()?;
        write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
        write_file(
            root,
            "package.json",
            r#"{"name":"calc","version":"1.0.0","scripts":{"test":"node --test"}}"#,
        )?;
        assert_ne!(
            self.old_return, self.new_return,
            "the seeded change must differ"
        );
        write_file(root, self.owner_path(), &self.owner(name))?;
        let (test_path, test_source) = self.test_file(name);
        write_file(root, test_path, &test_source)?;
        write_file(root, "change.diff", &self.diff(name))?;
        Ok(workspace)
    }

    fn read(&self) -> Result<Reading, String> {
        let workspace = self.workspace()?;
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&workspace.0)
            .args(["check", "--quiet", "--format", "json", "--root"])
            .arg(&workspace.0)
            .arg("--diff")
            .arg(workspace.0.join("change.diff"))
            .output()
            .map_err(|error| format!("spawn ripr check: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "ripr check exited {}:\nstdout:\n{}\nstderr:\n{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let report: Value =
            serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
        let findings = report["findings"]
            .as_array()
            .ok_or_else(|| format!("missing findings: {report}"))?;
        assert_eq!(findings.len(), 1, "one changed owner: {report}");
        let finding = findings.first().ok_or("missing finding")?;
        // Fixture construction: the changed statement is the return on line
        // 2 and the one test relates to the owner by a direct call.
        assert_eq!(finding["probe"]["file"], self.owner_path(), "{finding}");
        assert_eq!(finding["probe"]["line"], 2, "{finding}");
        let related = finding["related_tests"]
            .as_array()
            .ok_or_else(|| format!("missing related tests: {finding}"))?;
        assert_eq!(related.len(), 1, "{finding}");
        assert_eq!(
            related[0]["relation_reason"], "direct_owner_call",
            "{finding}"
        );
        let oracle_kind = related[0]["oracle_kind"]
            .as_str()
            .ok_or_else(|| format!("missing oracle kind: {finding}"))?;
        let names_loose_comparison = finding["missing"].as_array().is_some_and(|missing| {
            missing
                .iter()
                .filter_map(Value::as_str)
                .any(|line| line.contains("compares with loose `==`"))
        });
        let class = finding["classification"]
            .as_str()
            .ok_or_else(|| format!("missing class: {finding}"))?;
        Ok(Reading {
            class: class.to_string(),
            oracle_kind: oracle_kind.to_string(),
            names_loose_comparison,
        })
    }
}

fn assert_weak(label: &str, case: &Case<'_>) -> Result<(), String> {
    let reading = case.read()?;
    assert_eq!(reading.class, "weakly_exposed", "{label}");
    assert_eq!(reading.oracle_kind, "relational_check", "{label}");
    assert!(reading.names_loose_comparison, "{label}");
    Ok(())
}

fn assert_exposed(label: &str, case: &Case<'_>) -> Result<(), String> {
    let reading = case.read()?;
    assert_eq!(reading.class, "exposed", "{label}");
    assert_eq!(reading.oracle_kind, "exact_value", "{label}");
    assert!(!reading.names_loose_comparison, "{label}");
    Ok(())
}

const PORT: &str = "function port(env) {";
const PRICE: &str = "function price(q) {";

#[test]
fn a_loose_number_literal_does_not_pin_a_type_changing_edit() -> Result<(), String> {
    assert_weak(
        "dropped parseInt",
        &Case {
            head: PORT,
            old_return: "return parseInt(env.PORT, 10);",
            new_return: "return env.PORT;",
            assertion: "assert.equal(port({ PORT: '8080' }), 8080);",
        },
    )?;
    for new_return in [
        "return String(q * 3);",
        "return `${q * 3}`;",
        "return BigInt(q * 3);",
        "return [q * 3];",
    ] {
        assert_weak(
            new_return,
            &Case {
                head: PRICE,
                old_return: "return q * 3;",
                new_return,
                assertion: "assert.equal(price(2), 6);",
            },
        )?;
    }
    Ok(())
}

#[test]
fn a_strict_assertion_still_pins_a_type_changing_edit() -> Result<(), String> {
    assert_exposed(
        "strictEqual",
        &Case {
            head: PORT,
            old_return: "return parseInt(env.PORT, 10);",
            new_return: "return env.PORT;",
            assertion: "assert.strictEqual(port({ PORT: '8080' }), 8080);",
        },
    )?;
    assert_exposed(
        "deepStrictEqual",
        &Case {
            head: "function row(id, qty) {",
            old_return: "return { id, qty: Number(qty) };",
            new_return: "return { id, qty };",
            assertion: "assert.deepStrictEqual(row('a7', '12'), { id: 'a7', qty: 12 });",
        },
    )
}

#[test]
fn a_loose_string_or_deep_literal_does_not_pin_a_type_changing_edit() -> Result<(), String> {
    assert_weak(
        "element against a one-element slice",
        &Case {
            head: "function first(names) {",
            old_return: "return names[0];",
            new_return: "return names.slice(0, 1);",
            assertion: "assert.equal(first(['ann', 'bob']), 'ann');",
        },
    )?;
    assert_weak(
        "deepEqual leaf",
        &Case {
            head: "function row(id, qty) {",
            old_return: "return { id, qty: Number(qty) };",
            new_return: "return { id, qty };",
            assertion: "assert.deepEqual(row('a7', '12'), { id: 'a7', qty: 12 });",
        },
    )?;
    assert_weak(
        "test-local const",
        &Case {
            head: PORT,
            old_return: "return parseInt(env.PORT, 10);",
            new_return: "return env.PORT;",
            assertion: "const want = 8080;\n  assert.equal(port({ PORT: '8080' }), want);",
        },
    )
}

#[test]
fn a_loose_literal_still_pins_an_edit_that_keeps_the_type() -> Result<(), String> {
    for (label, new_return) in [
        ("number literal", "return q * 4;"),
        ("arithmetic operator", "return q - 3;"),
        ("exponent operator", "return q ** 3;"),
    ] {
        assert_exposed(
            label,
            &Case {
                head: PRICE,
                old_return: "return q * 3;",
                new_return,
                assertion: "assert.equal(price(2), 6);",
            },
        )?;
    }
    assert_exposed(
        "comparison operator",
        &Case {
            head: "function tier(p) {",
            old_return: r#"return p >= 1000 ? "silver" : "bronze";"#,
            new_return: r#"return p > 1000 ? "silver" : "bronze";"#,
            assertion: "assert.equal(tier(1000), 'silver');",
        },
    )?;
    assert_exposed(
        "deepEqual with a changed number",
        &Case {
            head: "function line(n) {",
            old_return: "return { count: n, total: n * 5 };",
            new_return: "return { count: n, total: n * 6 };",
            assertion: "assert.deepEqual(line(3), { count: 3, total: 15 });",
        },
    )?;
    assert_exposed(
        "string literal text",
        &Case {
            head: "function who(q) {",
            old_return: "return 'ann';",
            new_return: "return 'bob';",
            assertion: "assert.equal(who(1), 'ann');",
        },
    )?;
    assert_exposed(
        "test-local const with a changed number",
        &Case {
            head: PRICE,
            old_return: "return q * 3 + 10;",
            new_return: "return q * 3 + 20;",
            assertion: "const want = 16;\n  assert.equal(price(2), want);",
        },
    )
}

#[test]
fn a_loose_literal_pins_type_preserving_method_literal_edits() -> Result<(), String> {
    for (label, head, old_return, new_return, assertion) in [
        (
            "charAt",
            "function first(s) {",
            "return s.charAt(0);",
            "return s.charAt(1);",
            "assert.equal(first('ab'), 'a');",
        ),
        (
            "codePointAt",
            "function first(s) {",
            "return s.codePointAt(0);",
            "return s.codePointAt(1);",
            "assert.equal(first('ab'), 97);",
        ),
        (
            "slice",
            "function first(s) {",
            "return s.slice(0, 1);",
            "return s.slice(1, 2);",
            "assert.equal(first('ab'), 'a');",
        ),
    ] {
        assert_exposed(
            label,
            &Case {
                head,
                old_return,
                new_return,
                assertion,
            },
        )?;
    }
    Ok(())
}

#[test]
fn at_element_swap_with_loose_equal_and_mixed_row_reads_weak() -> Result<(), String> {
    let head = "export function pick(row) {";
    let assertion = "assert.equal(pick([8080, \"8080\"]), 8080);";
    for (label, old_return, new_return) in [
        ("at index", "return row.at(0);", "return row.at(1);"),
        (
            "at negative index",
            "return row.at(-1);",
            "return row.at(-2);",
        ),
        (
            "optional at index",
            "return row?.at(0);",
            "return row?.at(1);",
        ),
        (
            "spaced at index",
            "return row.at( 0 );",
            "return row.at( 1 );",
        ),
        (
            "at trailing comma",
            "return row.at(0,);",
            "return row.at(1,);",
        ),
        (
            "at unary plus index",
            "return row.at(+0);",
            "return row.at(+1);",
        ),
    ] {
        assert_weak(
            label,
            &Case {
                head,
                old_return,
                new_return,
                assertion,
            },
        )?;
    }
    Ok(())
}

#[test]
fn strict_equal_still_pins_at_element_swap() -> Result<(), String> {
    assert_exposed(
        "strictEqual on at swap",
        &Case {
            head: "export function pick(row) {",
            old_return: "return row.at(0);",
            new_return: "return row.at(1);",
            assertion: "assert.strictEqual(pick([8080, \"8080\"]), 8080);",
        },
    )
}

#[test]
fn a_loose_literal_still_pins_a_rewrite_between_string_forms() -> Result<(), String> {
    // A `+` chain with a string literal operand and a template literal are
    // strings whatever `n` holds, so the rewrite keeps the value's type.
    assert_exposed(
        "concatenation to template",
        &Case {
            head: "function label(n) {",
            old_return: r#"return "items: " + n;"#,
            new_return: "return `items: ${n}`;",
            assertion: "assert.equal(label(3), 'items: 3');",
        },
    )?;
    // The new value is a string only when `n` is: the chain has no literal.
    for (label, new_return) in [
        ("no literal operand", "return n + n;"),
        ("looser operator", r#"return n || "items: " + n;"#),
        (
            "literal read as a member",
            r#"return "items: ".length + n;"#,
        ),
    ] {
        assert_weak(
            label,
            &Case {
                head: "function label(n) {",
                old_return: r#"return "items: " + n;"#,
                new_return,
                assertion: "assert.equal(label(3), 'items: 3');",
            },
        )?;
    }
    Ok(())
}

#[test]
fn a_loose_number_literal_still_pins_a_count() -> Result<(), String> {
    // `.length` is a number whatever the owner returns.
    assert_exposed(
        "length of the result",
        &Case {
            head: "function names(list) {",
            old_return: "return list.filter((name) => name);",
            new_return: "return list;",
            assertion: "assert.equal(names(['ann', '', 'bob']).length, 2);",
        },
    )
}

#[test]
fn an_edit_outside_the_type_keeping_forms_reads_weak() -> Result<(), String> {
    // `+` also concatenates strings, an index selects another element and a
    // `BigInt` literal is another type.
    for (label, old_return, new_return) in [
        ("plus", "return q * 3;", "return q + 3;"),
        ("index", "return q[0];", "return q[1];"),
        ("bigint literal", "return 6;", "return 6n;"),
        // A key selects another property, whose type the line does not show.
        ("string key", "return q['a'];", "return q['b'];"),
    ] {
        assert_weak(
            label,
            &Case {
                head: PRICE,
                old_return,
                new_return,
                assertion: "assert.equal(price(2), 6);",
            },
        )?;
    }
    Ok(())
}

#[test]
fn a_declared_return_type_keeps_the_loose_literal_exact() -> Result<(), String> {
    assert_exposed(
        "declared number",
        &Case {
            head: "export function port(env: any): number {",
            old_return: "return parseInt(env.PORT, 10);",
            new_return: "return Number(env.PORT);",
            assertion: "assert.equal(port({ PORT: '8080px' }), 8080);",
        },
    )?;
    assert_exposed(
        "declared string",
        &Case {
            head: "export function tier(p: number): string {",
            old_return: "return p >= 1000 ? 'silver' : label(p);",
            new_return: "return p >= 1000 ? 'silver' : other(p);",
            assertion: "assert.equal(tier(1000), 'silver');",
        },
    )?;
    // No annotation, another annotation, or a literal of another type than
    // the declared one: the type is not shown.
    for (label, head, assertion) in [
        (
            "no annotation",
            "export function port(env: any) {",
            "assert.equal(port({ PORT: '8080' }), 8080);",
        ),
        (
            "union annotation",
            "export function port(env: any): number | string {",
            "assert.equal(port({ PORT: '8080' }), 8080);",
        ),
        (
            "member of the result",
            "export function port(env: any): number {",
            "assert.equal(port({ PORT: '8080' }).valueOf(), 8080);",
        ),
    ] {
        assert_weak(
            label,
            &Case {
                head,
                old_return: "return parseInt(env.PORT, 10);",
                new_return: "return env.PORT;",
                assertion,
            },
        )?;
    }
    Ok(())
}
