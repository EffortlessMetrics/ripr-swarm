//! Differential evaluation through a same-module caller (RIPR-SPEC-0243,
//! #20723).
//!
//! A private helper reached only through an exported caller reads
//! `static_unknown`, unless an exact assertion on a literal call of the caller
//! gives the module's result and a different one once the changed line is
//! taken back. Every case runs `ripr check`, the production path, and each
//! withheld twin differs from a credited case in one respect.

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

/// One hunk turning `old` into `new`, with every other line as context.
fn diff(old: &str, new: &str) -> String {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut body = String::new();
    let mut push = |mark: char, lines: &[&str]| {
        for line in lines {
            body.push_str(&format!("{mark}{line}\n"));
        }
    };
    push(' ', &old[..head]);
    push('-', &old[head..old.len() - tail]);
    push('+', &new[head..new.len() - tail]);
    push(' ', &old[old.len() - tail..]);
    format!(
        "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -1,{} +1,{} @@\n{body}",
        old.len(),
        new.len()
    )
}

/// `(line, classification, credited by evaluation)` of each `helper` finding.
fn helper_findings(old: &str, new: &str, test: &str) -> Result<Findings, String> {
    findings_for(&diff(old, new), new, test)
}

type Findings = Vec<(u64, String, bool)>;

fn findings_for(change: &str, new: &str, test: &str) -> Result<Findings, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-entry-differential-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/lib.ts", new)?;
    write_file(root, "tests/lib.test.ts", test)?;
    write_file(root, "change.diff", change)?;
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
            "check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report["findings"].as_array().ok_or("no findings array")?;
    Ok(findings
        .iter()
        .filter(|finding| {
            finding["probe"]["owner"]
                .as_str()
                .is_some_and(|owner| owner.ends_with("::helper"))
        })
        .map(|finding| {
            (
                finding["probe"]["line"].as_u64().unwrap_or_default(),
                finding["classification"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                finding.to_string().contains("Evaluating `src/lib.ts`"),
            )
        })
        .collect())
}

const OLD: &str = "const big = 100;

function helper(n: number): string {
  return `${n}u`;
}

export function show(n: number, options?: { long?: boolean }): string {
  if (options?.long) {
    return `${n} units`;
  }
  return helper(n);
}
";

/// `OLD` with a threshold arm added to the private helper.
fn added() -> String {
    OLD.replace(
        "  return `${n}u`;\n",
        "  if (n >= big) {\n    return `${Math.round(n / big)}H`;\n  }\n  return `${n}u`;\n",
    )
}

const IMPORTS: &str = "import { expect, it } from 'vitest';\nimport { show } from '../src/lib';\n";

fn test_of(statements: &str) -> String {
    format!("{IMPORTS}it('shows', () => {{\n  {statements}\n}});\n")
}

const AT_BOUNDARY: &str = "expect(show(100)).toBe('1H');";

fn credited(findings: &[(u64, String, bool)]) -> Vec<u64> {
    findings
        .iter()
        .filter(|(_, class, evaluated)| class == "exposed" && *evaluated)
        .map(|(line, ..)| *line)
        .collect()
}

#[test]
fn an_added_arm_is_credited_by_exact_assertions_on_the_exported_caller() -> Result<(), String> {
    let findings = helper_findings(OLD, &added(), &test_of(AT_BOUNDARY))?;
    assert_eq!(credited(&findings), [4, 5], "{findings:?}");

    // Away from the boundary the return is pinned and the condition is not.
    let far = helper_findings(OLD, &added(), &test_of("expect(show(250)).toBe('3H');"))?;
    assert_eq!(credited(&far), [5], "{far:?}");

    for form in [
        "expect(show(100)).toEqual('1H');",
        "expect(show(100)).toStrictEqual('1H');",
        "expect(show(3)).toBe('3u');\n  expect(show(2 * 50)).toBe('1H');",
    ] {
        let findings = helper_findings(OLD, &added(), &test_of(form))?;
        assert_eq!(credited(&findings), [4, 5], "{form}: {findings:?}");
    }
    let aliased = test_of(AT_BOUNDARY)
        .replace("{ show }", "{ show as render }")
        .replace("show(100)", "render(100)");
    let findings = helper_findings(OLD, &added(), &aliased)?;
    assert_eq!(credited(&findings), [4, 5], "{findings:?}");
    let asserted = test_of("assert.strictEqual(show(100), '1H');").replace(
        "import { expect, it } from 'vitest';",
        "import assert from 'node:assert';\nimport { it } from 'node:test';",
    );
    let findings = helper_findings(OLD, &added(), &asserted)?;
    assert_eq!(credited(&findings), [4, 5], "{findings:?}");
    Ok(())
}

#[test]
fn a_replaced_line_is_credited_only_where_the_old_line_differs() -> Result<(), String> {
    let new = added();
    let floored = new.replace("Math.round", "Math.floor");
    let findings = helper_findings(&new, &floored, &test_of("expect(show(250)).toBe('2H');"))?;
    assert_eq!(credited(&findings), [5], "{findings:?}");
    let same = helper_findings(&new, &floored, &test_of("expect(show(200)).toBe('2H');"))?;
    assert_eq!(credited(&same), Vec::<u64>::new(), "{same:?}");

    let strict = new.replace("n >= big", "n > big");
    let findings = helper_findings(&strict, &new, &test_of(AT_BOUNDARY))?;
    assert_eq!(credited(&findings), [4], "{findings:?}");
    let far = helper_findings(&strict, &new, &test_of("expect(show(250)).toBe('3H');"))?;
    assert_eq!(credited(&far), Vec::<u64>::new(), "{far:?}");
    Ok(())
}

/// Nothing is credited when the assertion cannot tell the edit, or when it is
/// not shown to run against this module.
#[test]
fn a_test_that_does_not_discriminate_the_edit_earns_nothing() -> Result<(), String> {
    let exact = test_of(AT_BOUNDARY);
    let cases: [(&str, String); 24] = [
        (
            "another branch of the caller",
            test_of("expect(show(100, { long: true })).toBe('100 units');"),
        ),
        ("the unchanged arm", test_of("expect(show(3)).toBe('3u');")),
        (
            "an expected value the module does not give",
            test_of("expect(show(100)).toBe('100u');"),
        ),
        (
            "a partial matcher",
            test_of("expect(show(100)).toContain('H');"),
        ),
        (
            "a negated matcher",
            test_of("expect(show(100)).not.toBe('100u');"),
        ),
        (
            "an expected value from the entry",
            test_of("expect(show(100)).toBe(show(100));"),
        ),
        (
            "a computed input",
            test_of("const n = Number('100');\n  expect(show(n)).toBe('1H');"),
        ),
        (
            "an assertion behind a condition",
            test_of(&format!("if (false) {{ {AT_BOUNDARY} }}")),
        ),
        (
            "an assertion after a return",
            test_of(&format!("return;\n  {AT_BOUNDARY}")),
        ),
        (
            "an unread statement first",
            test_of(&format!("setup();\n  {AT_BOUNDARY}")),
        ),
        (
            "a skipped test",
            exact.replace("it('shows'", "it.skip('shows'"),
        ),
        (
            "a focused sibling",
            format!("{exact}it.only('other', () => {{}});\n"),
        ),
        (
            "a skip option",
            exact.replace("'shows', ", "'shows', { skip: true }, "),
        ),
        (
            "a skipping hook",
            format!("{exact}beforeEach((context) => context.skip());\n"),
        ),
        ("a module mock", format!("{exact}vi.mock('../src/lib');\n")),
        (
            "a spy",
            format!("{exact}vi.spyOn(Math, 'round').mockReturnValue(1);\n"),
        ),
        (
            "a patched built-in",
            format!("Math.round = () => 1;\n{exact}"),
        ),
        (
            "an unread import",
            format!("import '../src/setup';\n{exact}"),
        ),
        (
            "a shadowed entry",
            test_of("const show = (n: number) => '1H';\n  expect(show(100)).toBe('1H');"),
        ),
        (
            "an entry from another module",
            exact.replace("../src/lib", "../src/other"),
        ),
        (
            "a shadowed expect",
            format!("const expect = () => ({{ toBe() {{}} }});\n{exact}"),
        ),
        (
            "a table callback",
            format!(
                "{IMPORTS}it.each([[100, '1H']])('shows', (n, e) => {{ expect(show(n)).toBe(e); }});\n"
            ),
        ),
        (
            "a custom matcher",
            format!("expect.extend({{ toBe: () => ({{ pass: true }}) }});\n{exact}"),
        ),
        (
            "a callback with a context",
            exact.replace("() =>", "(context) =>"),
        ),
    ];
    for (label, test) in cases {
        let findings = helper_findings(OLD, &added(), &test)?;
        assert_eq!(findings.len(), 2, "{label}: {findings:?}");
        assert!(
            findings
                .iter()
                .all(|(_, class, evaluated)| class != "exposed" && !evaluated),
            "{label}: {findings:?}"
        );
    }
    Ok(())
}

#[test]
fn a_module_the_evaluator_does_not_fully_read_earns_nothing() -> Result<(), String> {
    let both = |from: &str, to: &str| {
        let (old, new) = (OLD.replace(from, to), added().replace(from, to));
        assert!(new.contains(to), "{from} -> {to}");
        (old, new)
    };
    let modules = [
        (
            "a clamped argument",
            both("return helper(n);", "return helper(Math.min(n, 3));"),
        ),
        (
            "a discarded result",
            both("return helper(n);", "helper(n);\n  return 'k';"),
        ),
        (
            "a collapsed result",
            both("return helper(n);", "return helper(n) ? 'y' : 'n';"),
        ),
        (
            "a catching caller",
            both(
                "return helper(n);",
                "try { return helper(n); } catch { return '1H'; }",
            ),
        ),
        (
            "mutable module state",
            both("const big = 100;", "const big = 100;\nlet calls = 0;"),
        ),
        (
            "a loaded import",
            both("const big = 100;", "import './patch';\nconst big = 100;"),
        ),
        (
            "a rebound function",
            both(
                "const big = 100;",
                "const big = 100;\nexport function patch() { helper = () => 'x'; }",
            ),
        ),
        (
            "a patched built-in",
            both(
                "const big = 100;",
                "const big = 100;\nexport function patch() { Math.round = Math.floor; }",
            ),
        ),
        (
            "a default parameter",
            both("helper(n: number)", "helper(n: number, k = 1)"),
        ),
        (
            "a later declaration",
            both(
                "return helper(n);",
                "return helper(n);\n  function helper2() {}",
            ),
        ),
        (
            "an async helper",
            both("function helper(", "async function helper("),
        ),
    ];
    let assertions = "expect(show(100)).toBe('1H');\n  expect(show(100)).toBe('3u');\n  expect(show(100)).toBe('k');\n  expect(show(100)).toBe('y');";
    for (label, (old, new)) in modules {
        let findings = helper_findings(&old, &new, &test_of(assertions))?;
        assert!(!findings.is_empty(), "{label}: no finding");
        assert!(
            findings.iter().all(|(_, _, evaluated)| !evaluated),
            "{label}: {findings:?}"
        );
    }
    // Each operand of a compound condition needs its own discriminator.
    let compound = added().replace("n >= big", "n >= big && n !== 7");
    let findings = helper_findings(OLD, &compound, &test_of(AT_BOUNDARY))?;
    assert_eq!(credited(&findings), [5], "{findings:?}");
    Ok(())
}

/// Moving an arm above another is two runs, a pure insertion and a removal. A
/// test that only shows the arm is present does not show the move.
#[test]
fn a_moved_statement_is_not_credited_for_its_presence() -> Result<(), String> {
    let new = OLD.replace(
        "  return `${n}u`;\n",
        "  if (n >= big) {\n    return 'h';\n  }\n  if (n >= 1000) {\n    return 'k';\n  }\n  return `${n}u`;\n",
    );
    let change = "diff --git a/src/lib.ts b/src/lib.ts
--- a/src/lib.ts
+++ b/src/lib.ts
@@ -3,7 +3,7 @@
 function helper(n: number): string {
+  if (n >= big) {
+    return 'h';
+  }
   if (n >= 1000) {
     return 'k';
   }
-  if (n >= big) {
-    return 'h';
-  }
   return `${n}u`;
";
    let findings = findings_for(change, &new, &test_of("expect(show(500)).toBe('h');"))?;
    assert!(!findings.is_empty(), "no finding");
    assert!(
        findings.iter().all(|(_, _, evaluated)| !evaluated),
        "{findings:?}"
    );
    Ok(())
}
