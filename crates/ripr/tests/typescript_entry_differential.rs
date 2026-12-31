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
    findings_in(&diff(old, new), new, test, &[])
}

type Findings = Vec<(u64, String, bool)>;

fn findings_in(
    change: &str,
    new: &str,
    test: &str,
    extra: &[(&str, &str)],
) -> Result<Findings, String> {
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
    for (path, contents) in extra {
        write_file(root, path, contents)?;
    }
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

export function show(n: number, long?: boolean): string {
  if (long) {
    return `${n} units`;
  }
  return helper(n);
}
";

/// `OLD` with a threshold arm added to the private helper.
fn added() -> String {
    OLD.replace(
        "  return `${n}u`;\n",
        "  if (n >= big) {\n    return `${n / big}H`;\n  }\n  return `${n}u`;\n",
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
    let far = helper_findings(OLD, &added(), &test_of("expect(show(250)).toBe('2.5H');"))?;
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
    Ok(())
}

/// A finding was reported, and evaluation credited none. The ladder names its
/// own unknown where it reads no oracle.
fn uncredited(label: &str, findings: &[(u64, String, bool)]) {
    assert!(!findings.is_empty(), "{label}: no finding");
    assert!(
        findings
            .iter()
            .all(|(_, class, evaluated)| class != "exposed" && !evaluated),
        "{label}: {findings:?}"
    );
}

/// Every finding of the helper stays `static_unknown`, with no evaluation.
fn withheld(label: &str, findings: &[(u64, String, bool)]) {
    assert!(!findings.is_empty(), "{label}: no finding");
    assert!(
        findings
            .iter()
            .all(|(_, class, evaluated)| class == "static_unknown" && !evaluated),
        "{label}: {findings:?}"
    );
}

/// Nothing is credited when the assertion cannot tell the edit, or when it is
/// not shown to run against this module.
#[test]
fn a_test_that_does_not_discriminate_the_edit_earns_nothing() -> Result<(), String> {
    let exact = test_of(AT_BOUNDARY);
    let cases: [(&str, String); 19] = [
        (
            "another branch of the caller",
            test_of("expect(show(100, true)).toBe('100 units');"),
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
            "a skip option",
            exact.replace("'shows', ", "'shows', { skip: true }, "),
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
            "a callback with a context",
            exact.replace("() =>", "(context) =>"),
        ),
    ];
    for (label, test) in cases {
        let findings = helper_findings(OLD, &added(), &test)?;
        assert_eq!(findings.len(), 2, "{label}: {findings:?}");
        uncredited(label, &findings);
    }
    // A statement after the test that skips, patches or replaces what it reads.
    #[rustfmt::skip]
    let after = [
        "it.only('other', () => {});",
        "beforeEach((context) => context.skip());",
        "vi.mock('../src/lib');",
        "vi.spyOn(Math, 'round').mockReturnValue(1);",
        "expect.extend({ toBe: () => ({ pass: true }) });",
        "it('z', () => { expect['extend']({}); });",
        "it('z', () => { (expect as any)['ext' + 'end']({}); });",
        "it('z', () => { const e = expect; e['extend']({}); });",
        "it('z', ({ expect: e }) => { e['extend']({}); });",
        "it('z', (context) => { context.expect['extend']({}); });",
        "it('z', (context) => { const e = context.expect; e['extend']({}); });",
        "it('z', () => { jest['spyOn'](Math, 'round'); });",
        "it('z', () => { assert['strictEqual'] = () => {}; });",
        "it('z', () => { it['on' + 'ly']('y', () => {}); });",
        "it('z', () => { vitest.stubGlobal('Math', {}); });",
        "it('z', () => { helpers.stubGlobal('Math', {}); });",
        "it('z', () => { helpers.stubEnv('TZ', 'UTC'); });",
    ];
    for statement in after {
        let findings = helper_findings(OLD, &added(), &format!("{exact}{statement}\n"))?;
        assert_eq!(findings.len(), 2, "{statement}: {findings:?}");
        uncredited(statement, &findings);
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
    #[rustfmt::skip]
    let modules = [
        ("a clamped argument", both("return helper(n);", "return helper(n % 4);")),
        ("a discarded result", both("return helper(n);", "helper(n);\n  return 'k';")),
        ("a collapsed result", both("return helper(n);", "return helper(n) ? 'y' : 'n';")),
        ("a catching caller", both("return helper(n);", "try { return helper(n); } catch { return '1H'; }")),
        ("mutable module state", both("const big = 100;", "const big = 100;\nlet calls = 0;")),
        ("a loaded import", both("const big = 100;", "import './patch';\nconst big = 100;")),
        ("a rebound function", both("const big = 100;", "const big = 100;\nexport function patch() { helper = () => 'x'; }")),
        ("a patched built-in", both("const big = 100;", "const big = 100;\nexport function patch() { Math.round = Math.floor; }")),
        ("a default parameter", both("helper(n: number)", "helper(n: number, k = 1)")),
        ("a later declaration", both("return helper(n);", "return helper(n);\n  function helper2() {}")),
        ("an async helper", both("function helper(", "async function helper(")),
    ];
    // One test each, so a failing assertion silences no other.
    let assertions: String = ["'1H'", "'0u'", "'k'", "'y'"]
        .iter()
        .map(|expected| {
            format!(
                "it('{}', () => {{ expect(show(100)).toBe({expected}); }});\n",
                expected.len()
            )
        })
        .collect();
    let assertions = format!("{IMPORTS}{assertions}");
    for (label, (old, new)) in modules {
        let findings = helper_findings(&old, &new, &assertions)?;
        uncredited(label, &findings);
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
    let findings = findings_in(change, &new, &test_of("expect(show(500)).toBe('h');"), &[])?;
    uncredited("a moved arm", &findings);
    Ok(())
}

const SUITE_IMPORTS: &str =
    "import { describe, expect, it } from 'vitest';\nimport { show } from '../src/lib';\n";

/// A `describe` body, or the file, that can stop before it registers the test
/// runs no assertion.
#[test]
fn a_registration_that_may_not_happen_earns_nothing() -> Result<(), String> {
    let case = format!("it('shows', () => {{ {AT_BOUNDARY} }});");
    let suite =
        |head: &str| format!("{SUITE_IMPORTS}describe('d', () => {{\n{head}\n{case}\n}});\n");
    // Everything the reading continues past.
    let read = suite(
        "  const k = 1;\n  let s = 'x';\n  interface Shape { n: number }\n  type Name = string;\n  it('other', () => { const n = k; const v = show(n); expect(v).toBe('1u'); });\n  it('throws', () => { expect(() => show(1)).not.toThrow(); expect(() => { show(2); }).not.toThrow(); });\n  describe('inner', function () {});",
    );
    let findings = helper_findings(OLD, &added(), &read)?;
    assert_eq!(credited(&findings), [4, 5], "{findings:?}");

    for head in [
        "  if (!process.env.RUN_ME) return;",
        "  if (true) return;",
        "  { return; }",
        "  for (const x of [1]) return;",
        "  while (true) { return; }",
        "  switch (process.env.MODE) { case 'fast': case undefined: return; }",
        "  try { return; } finally {}",
        "  label: return;",
        "  return;",
        "  throw new Error('x');",
        "  setup();",
        "  const skipped = bail();",
        "  class C { static { throw 1; } }",
        "  describe('inner', () => { if (true) throw new Error('x'); });",
        "  describe('inner', async () => { await ready; });",
        "  describe('inner', async () => {});",
    ] {
        let findings = helper_findings(OLD, &added(), &suite(head))?;
        withheld(head, &findings);
    }
    for (label, test) in [
        (
            "an outer describe returns",
            format!(
                "{SUITE_IMPORTS}describe('o', () => {{\n  if (true) return;\n  describe('d', () => {{ {case} }});\n}});\n"
            ),
        ),
        (
            "a mocha function form",
            format!(
                "{SUITE_IMPORTS}describe('d', function () {{\n  if (!process.env.RUN_ME) {{ return; }}\n  {case}\n}});\n"
            ),
        ),
    ] {
        let findings = helper_findings(OLD, &added(), &test)?;
        withheld(label, &findings);
    }
    // A statement at the top of the file, before or after the test.
    for head in [
        "if (process.env.RUN_ME) { run(); }",
        "throw new Error('x');",
        "require('../src/patch');",
        "const p = require('../src/patch');",
        "await import('../src/patch');",
        "it('ends', () => { process.exit(0); });",
        "it('ends', function () { this.skip(); });",
        "it('patches', () => { delete Math.round; });",
    ] {
        let findings = helper_findings(OLD, &added(), &format!("{SUITE_IMPORTS}{head}\n{case}\n"))?;
        withheld(head, &findings);
    }
    let test = format!("import '../src/patch';\n{SUITE_IMPORTS}{case}\n");
    withheld(
        "a side-effect import",
        &helper_findings(OLD, &added(), &test)?,
    );
    Ok(())
}

/// An assertion after one that fails never runs.
#[test]
fn an_assertion_after_a_failing_or_unread_one_earns_nothing() -> Result<(), String> {
    let held = test_of(&format!("expect(show(3)).toBe('3u');\n  {AT_BOUNDARY}"));
    let findings = helper_findings(OLD, &added(), &held)?;
    assert_eq!(credited(&findings), [4, 5], "{findings:?}");
    for first in [
        "expect(1).toBe(2);",
        "expect(show(3)).toBe('4u');",
        "expect(show(3)).toContain('u');",
        "expect(other()).toBe(1);",
    ] {
        let test = test_of(&format!("{first}\n  {AT_BOUNDARY}"));
        let findings = helper_findings(OLD, &added(), &test)?;
        withheld(first, &findings);
    }
    Ok(())
}

/// Two added lines where one masks the other: the first taken back alone
/// differs, the old module does not.
#[test]
fn a_change_the_whole_old_module_does_not_show_earns_nothing() -> Result<(), String> {
    let new = "function helper(n: number): string {
  if (n === 1) { return '1u'; }
  const unit = 'u';
  if (n === 1) { return 'b'; }
  return `${n}${unit}`;
}

export function show(n: number): string {
  return helper(n);
}
";
    let hunk = |second: char| {
        format!(
            "diff --git a/src/lib.ts b/src/lib.ts
--- a/src/lib.ts
+++ b/src/lib.ts
@@ -1,{} +1,6 @@
 function helper(n: number): string {{
+  if (n === 1) {{ return '1u'; }}
   const unit = 'u';
{second}  if (n === 1) {{ return 'b'; }}
   return `${{n}}${{unit}}`;
 }}
",
            if second == '+' { 4 } else { 5 }
        )
    };
    let test = test_of("expect(show(1)).toBe('1u');");
    // With the masked line already there, the same assertion is credited.
    let findings = findings_in(&hunk(' '), new, &test, &[])?;
    assert_eq!(credited(&findings), [2], "{findings:?}");
    let findings = findings_in(&hunk('+'), new, &test, &[])?;
    withheld("masked lines", &findings);
    Ok(())
}

/// A runner config can skip, exclude or automock the test without any line of
/// the test file saying so.
#[test]
fn a_runner_setting_that_may_stop_the_test_earns_nothing() -> Result<(), String> {
    let (new, test) = (added(), test_of(AT_BOUNDARY));
    let change = diff(OLD, &new);
    let plain = "import { defineConfig } from 'vitest/config';\nexport default defineConfig({ test: { globals: true } });\n";
    let findings = findings_in(&change, &new, &test, &[("vitest.config.ts", plain)])?;
    assert_eq!(credited(&findings), [4, 5], "{findings:?}");
    for (path, contents) in [
        (
            "vitest.config.ts",
            "export default { test: { setupFiles: ['./s.ts'] } };\n",
        ),
        (
            "vitest.config.ts",
            "export default { test: { exclude: ['tests/**'] } };\n",
        ),
        ("jest.config.js", "module.exports = { automock: true };\n"),
        (
            "vitest.config.ts",
            "export default { test: { environment: './env.ts' } };\n",
        ),
        ("jest.config.js", "module.exports = { testEnvironment: 'node' };\n"),
        (
            "vitest.config.ts",
            "export default { define: { 'Math.ceil': 'Math.floor' } };\n",
        ),
        ("vitest.config.ts", "export default { extends: './base' };\n"),
        (
            "vitest.config.ts",
            "import base from './base';\nexport default base;\n",
        ),
        ("vitest.config.ts", "export { default } from './base';\n"),
        ("package.json", r#"{"jest":{"automock":true}}"#),
    ] {
        let findings = findings_in(&change, &new, &test, &[(path, contents)])?;
        uncredited(contents, &findings);
    }
    Ok(())
}

/// Names and statements that look like the ones read and are not.
#[test]
fn a_lookalike_binding_or_receiver_earns_nothing() -> Result<(), String> {
    let new = format!(
        "{}export const input = 3;\nexport function pretend() {{ return {{ toBe() {{}} }}; }}\n",
        added()
    );
    let old = format!(
        "{}export const input = 3;\nexport function pretend() {{ return {{ toBe() {{}} }}; }}\n",
        OLD
    );
    let after = format!("expect(show(3)).toBe('3u');\n  {AT_BOUNDARY}");
    let findings = helper_findings(&old, &new, &test_of(&after))?;
    assert_eq!(credited(&findings), [4, 5], "{findings:?}");
    for (label, test) in [
        (
            "an owner export imported as expect",
            test_of(&after)
                .replace("{ expect, it }", "{ it }")
                .replace("{ show }", "{ show, pretend as expect }"),
        ),
        (
            "an owner export imported as it",
            test_of(&after)
                .replace("{ expect, it }", "{ expect }")
                .replace("{ show }", "{ show, pretend as it }"),
        ),
        (
            "an owner export imported as Infinity",
            test_of("expect(show(Infinity)).toBe('InfinityH');")
                .replace("{ show }", "{ show, input as Infinity }"),
        ),
        (
            "another runner name imported as it",
            test_of(&after).replace("{ expect, it }", "{ expect, vitest as it }"),
        ),
    ] {
        let findings = helper_findings(&old, &new, &test)?;
        uncredited(label, &findings);
    }
    Ok(())
}

/// Callbacks of two files can start at the same offset.
#[test]
fn a_failing_assertion_in_one_file_does_not_silence_another() -> Result<(), String> {
    let failing = test_of("expect(show(3)).toBe('4u');");
    let change = diff(OLD, &added());
    let findings = findings_in(
        &change,
        &added(),
        &test_of(AT_BOUNDARY),
        &[("tests/a.test.ts", &failing)],
    )?;
    assert_eq!(credited(&findings), [4, 5], "{findings:?}");
    Ok(())
}

/// A sibling test or a line of the file that could patch a matcher or a
/// built-in: the file is read from a whitelist, so each is refused without
/// being named.
#[test]
fn a_file_with_anything_outside_the_whitelist_earns_nothing() -> Result<(), String> {
    let exact = test_of(AT_BOUNDARY);
    let sibling = |body: &str| format!("{exact}it('z', async () => {{ {body} }});\n");
    #[rustfmt::skip]
    let bodies = [
        "(expect(0) as any).constructor.addMethod('toBe', function () {});",
        "(expect(0) as any)['construc' + 'tor'].addMethod('toBe', function () {});",
        "expect(0).constructor('x');",
        "chai.Assertion.addMethod('toBe', function () {});",
        "const m = await import('vitest');",
        "await import('./patch');",
        "require('node:assert').strictEqual = () => {};",
        "(await import('node:assert')).default.strictEqual = () => {};",
        "expect(() => { (expect as any).extend({}); }).not.toThrow();",
        "expect(() => Math.random()).not.toThrow();",
        "expect(show(Math.random())).toBe('1u');",
        "const x = expect;",
        "const x = { a: chai };",
        "const o = { toString() { return 'x'; } };",
        "expect(1).toEqual(expect.any(Number));",
        "[1].forEach(show);",
        "let v; v = show(1);",
    ];
    for body in bodies {
        withheld(body, &helper_findings(OLD, &added(), &sibling(body))?);
    }
    #[rustfmt::skip]
    let files = [
        format!("{exact}it('z', (ctx) => {{ ctx['expect']['extend']({{}}); }});\n"),
        format!("{exact}it('z', function (ctx) {{}});\n"),
        format!("{exact}function helperOfTheFile() {{}}\n"),
        format!("import {{ chai }} from 'vitest';\n{exact}"),
        format!("import {{ vi }} from 'vitest';\n{exact}"),
        format!("import * as V from 'vitest';\n{exact}"),
        format!("import chai from 'chai';\n{exact}"),
        format!("import {{ expect as e }} from 'vitest';\n{exact}"),
        format!("import {{ setup }} from '../src/setup';\n{exact}"),
        format!("import {{ type Setup }} from '../src/setup';\n{exact}"),
    ];
    for test in files {
        withheld(&test, &helper_findings(OLD, &added(), &test)?);
    }
    let typed = format!("import type {{ Setup }} from '../src/setup';\n{exact}");
    let findings = helper_findings(OLD, &added(), &typed)?;
    assert_eq!(credited(&findings), [4, 5], "{findings:?}");
    // An export the test calls must not reach the runner either.
    let patching = |module: &str| {
        format!("{module}export function patch() {{ ({{}} as any).constructor; }}\n")
    };
    let findings = helper_findings(&patching(OLD), &patching(&added()), &exact)?;
    uncredited("a module that reaches a constructor", &findings);
    Ok(())
}
