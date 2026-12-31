//! RIPR-SPEC-0243 rule 11 / #17987: an assertion that runs only under a
//! process-environment condition, after an environment-guarded early
//! `return`, or in a loop over an empty array literal earns no credit and is
//! named by `typescript_conditional_assertion_withheld`. A condition on the
//! test's own data keeps its credit and the
//! `typescript_conditional_assertion_credit` disclosure.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const WITHHELD: &str = "typescript_conditional_assertion_withheld";
const CREDIT: &str = "typescript_conditional_assertion_credit";

#[derive(Clone, Copy)]
enum Flavor {
    /// Vitest `expect` in a TypeScript ES module.
    Vitest,
    /// `node:test` with `node:assert` in a CommonJS file.
    NodeAssert,
}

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

/// What one analyzed test body reads: the finding's class and the
/// conditional-assertion limitation details of the run.
struct Reading {
    class: String,
    details: Vec<String>,
}

impl Reading {
    fn names(&self, limitation: &str) -> bool {
        self.details
            .iter()
            .any(|detail| detail.starts_with(&format!("{limitation}: ")))
    }
}

impl Workspace {
    fn new(flavor: Flavor, body: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
        let root = parent.join(format!(
            "ripr-ts-environment-assertion-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
        let workspace = Self(root);
        let root = &workspace.0;
        match flavor {
            Flavor::Vitest => {
                write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
                write_file(
                    root,
                    "package.json",
                    r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
                )?;
                write_file(
                    root,
                    "src/m.ts",
                    "export function price(qty: number): number {\n  return qty * 6;\n}\n",
                )?;
                write_file(
                    root,
                    "test/m.test.ts",
                    &format!(
                        "import {{ expect, it }} from 'vitest';\nimport {{ price }} from '../src/m';\nit('p', () => {{\n{body}\n}});\n"
                    ),
                )?;
                write_file(
                    root,
                    "change.diff",
                    "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,3 +1,3 @@\n export function price(qty: number): number {\n-  return qty * 5;\n+  return qty * 6;\n }\n",
                )?;
            }
            Flavor::NodeAssert => {
                write_file(root, "ripr.toml", "[languages]\nenabled = ['javascript']\n")?;
                write_file(
                    root,
                    "package.json",
                    r#"{"name":"calc","version":"1.0.0","scripts":{"test":"node --test"}}"#,
                )?;
                write_file(
                    root,
                    "lib/calc.js",
                    "function price(q) {\n  return q * 4;\n}\nmodule.exports = { price };\n",
                )?;
                write_file(
                    root,
                    "test/calc.test.js",
                    &format!(
                        "const test = require('node:test');\nconst assert = require('node:assert');\nconst {{ price }} = require('../lib/calc');\ntest('price', () => {{\n{body}\n}});\n"
                    ),
                )?;
                write_file(
                    root,
                    "change.diff",
                    "diff --git a/lib/calc.js b/lib/calc.js\n--- a/lib/calc.js\n+++ b/lib/calc.js\n@@ -1,4 +1,4 @@\n function price(q) {\n-  return q * 3;\n+  return q * 4;\n }\n module.exports = { price };\n",
                )?;
            }
        }
        Ok(workspace)
    }

    fn reading(&self) -> Result<Reading, String> {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--quiet", "--format", "json", "--root"])
            .arg(&self.0)
            .arg("--diff")
            .arg(self.0.join("change.diff"))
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
        // Fixture construction: the changed line is the owner's return and
        // the one test relates to the owner.
        assert_eq!(finding["probe"]["line"], 2, "{finding}");
        assert_eq!(finding["probe"]["family"], "return_value", "{finding}");
        assert_eq!(
            finding["related_tests"].as_array().map(Vec::len),
            Some(1),
            "the test must relate to the owner: {finding}"
        );
        let class = finding["classification"]
            .as_str()
            .ok_or_else(|| format!("missing class: {finding}"))?
            .to_string();
        let details = report["analysis_outcome"]["outcome"]["limitations"]
            .as_array()
            .map(|limitations| {
                limitations
                    .iter()
                    .filter_map(|limitation| limitation["bounded_detail"].as_str())
                    .filter(|detail| detail.starts_with("typescript_conditional_"))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Ok(Reading { class, details })
    }
}

fn read(flavor: Flavor, body: &str) -> Result<Reading, String> {
    Workspace::new(flavor, body)?.reading()
}

fn assert_withheld(flavor: Flavor, body: &str) -> Result<(), String> {
    let reading = read(flavor, body)?;
    assert_eq!(reading.class, "weakly_exposed", "{body}");
    assert!(reading.names(WITHHELD), "{body}: {:?}", reading.details);
    assert!(!reading.names(CREDIT), "{body}: {:?}", reading.details);
    Ok(())
}

fn assert_exposed(flavor: Flavor, body: &str) -> Result<Reading, String> {
    let reading = read(flavor, body)?;
    assert_eq!(reading.class, "exposed", "{body}");
    assert!(!reading.names(WITHHELD), "{body}: {:?}", reading.details);
    Ok(reading)
}

#[test]
fn an_assertion_gated_on_the_environment_earns_no_credit() -> Result<(), String> {
    for body in [
        "  if (!process.env.NEVER_SET_X) return;\n  expect(price(2)).toBe(10);",
        "  if (process.platform === 'win32') { console.log('skip'); return; }\n  expect(price(2)).toBe(10);",
        "  if (process.env.X) { expect(price(2)).toBe(10); }",
        "  if (process.platform === 'win32') { expect(price(2)).toBe(10); }",
        "  switch (process.platform) { case 'win32': expect(price(2)).toBe(10); break; }",
        // A trailing empty `default:` runs no assertion on other platforms.
        "  switch (process.platform) { case 'win32': expect(price(2)).toBe(10); break; default: }",
        "  switch (process.platform) { default: expect(price(2)).toBe(10); break; case 'win32': }",
    ] {
        assert_withheld(Flavor::Vitest, body)?;
    }
    for body in [
        "  if (process.env.RUN_SLOW) {\n    assert.strictEqual(price(2), 6);\n  }",
        "  if (process.platform === 'win32') { assert.strictEqual(price(2), 6); }",
        "  if (process.version) return;\n  assert.strictEqual(price(2), 6);",
    ] {
        assert_withheld(Flavor::NodeAssert, body)?;
    }
    Ok(())
}

#[test]
fn an_assertion_in_a_loop_over_an_empty_array_literal_earns_no_credit() -> Result<(), String> {
    assert_withheld(
        Flavor::Vitest,
        "  for (const [a, b] of []) { expect(price(a)).toBe(b); }",
    )?;
    assert_withheld(
        Flavor::NodeAssert,
        "  for (const [a, b] of []) { assert.strictEqual(price(a), b); }",
    )
}

#[test]
fn the_unconditional_assertion_stays_exposed_and_undisclosed() -> Result<(), String> {
    let vitest = assert_exposed(Flavor::Vitest, "  expect(price(2)).toBe(10);")?;
    assert!(vitest.details.is_empty(), "{:?}", vitest.details);
    let node = assert_exposed(Flavor::NodeAssert, "  assert.strictEqual(price(2), 6);")?;
    assert!(node.details.is_empty(), "{:?}", node.details);
    Ok(())
}

#[test]
fn a_condition_on_the_tests_own_data_keeps_credit_and_is_disclosed() -> Result<(), String> {
    for body in [
        "  const r = price(2);\n  if (r > 0) { expect(r).toBe(10); }",
        // The early-return guard is disclosed like a branch.
        "  const r = price(2);\n  if (r === undefined) return;\n  expect(r).toBe(10);",
    ] {
        let reading = assert_exposed(Flavor::Vitest, body)?;
        assert!(reading.names(CREDIT), "{body}: {:?}", reading.details);
    }
    // A `node:assert` body is disclosed too.
    for body in [
        "  const r = price(2);\n  if (r) { assert.strictEqual(r, 6); }",
        "  const r = price(2);\n  if (!r) return;\n  assert.strictEqual(r, 6);",
    ] {
        let reading = assert_exposed(Flavor::NodeAssert, body)?;
        assert!(reading.names(CREDIT), "{body}: {:?}", reading.details);
    }
    Ok(())
}

#[test]
fn environment_reads_that_do_not_gate_the_assertion_keep_credit() -> Result<(), String> {
    for body in [
        // Both arms assert: one of them runs.
        "  if (process.platform === 'win32') { expect(price(2)).toBe(10); } else { expect(price(2)).toBe(10); }",
        "  switch (process.platform) { case 'win32': expect(price(2)).toBe(10); break; default: expect(price(2)).toBe(10); }",
        // An empty arm that falls through into an asserting arm still asserts.
        "  switch (process.platform) { case 'win32': case 'linux': expect(price(2)).toBe(10); break; default: expect(price(2)).toBe(10); }",
        // The environment branch holds no assertion.
        "  if (process.env.DEBUG) { console.log('x'); }\n  expect(price(2)).toBe(10);",
        // A guard that throws fails the test instead of passing it.
        "  if (!process.env.HOME) throw new Error('no home');\n  expect(price(2)).toBe(10);",
        // A populated table runs its rows.
        "  for (const [a, b] of [[2, 10]]) { expect(price(a)).toBe(b); }",
    ] {
        assert_exposed(Flavor::Vitest, body)?;
    }
    assert_exposed(
        Flavor::NodeAssert,
        "  const q = process.env.QTY ? 2 : 2;\n  assert.strictEqual(price(q), 6);",
    )?;
    // An assertion before the guard has already run and keeps its credit;
    // the one after the guard is withheld and named.
    let reading = read(
        Flavor::Vitest,
        "  expect(price(2)).toBe(10);\n  if (!process.env.MORE) return;\n  expect(price(3)).toBe(15);",
    )?;
    assert_eq!(reading.class, "exposed");
    assert!(reading.names(WITHHELD), "{:?}", reading.details);
    Ok(())
}

/// #18640: the environment `return` sits inside another statement. Each body
/// passes under real Vitest with the variable set although the expected
/// value is wrong, so the assertion after it cannot earn credit.
#[test]
fn a_nested_environment_return_withholds_what_follows_its_statement() -> Result<(), String> {
    for body in [
        "  const data = 1;\n  if (data) { if (process.env.CI) return; }\n  expect(price(2)).toBe(10);",
        "  try { if (process.env.CI) return; } finally {}\n  expect(price(2)).toBe(10);",
        "  { if (process.env.CI) return; }\n  expect(price(2)).toBe(10);",
        "  for (const x of [1]) { if (process.env.CI) return; }\n  expect(price(2)).toBe(10);",
        "  switch (1) { case 1: if (process.env.CI) return; }\n  expect(price(2)).toBe(10);",
        // A data-conditioned `return` under an environment condition.
        "  const x = true;\n  if (process.env.CI) { if (x) return; }\n  expect(price(2)).toBe(10);",
        // The guard has an `else` that does not assert.
        "  if (process.env.CI) { return; } else { console.log(1); }\n  expect(price(2)).toBe(10);",
    ] {
        assert_withheld(Flavor::Vitest, body)?;
    }
    assert_withheld(
        Flavor::NodeAssert,
        "  const data = 1;\n  if (data) { if (process.env.CI) return; }\n  assert.strictEqual(price(2), 6);",
    )
}

/// #18640: an arm that is itself a one-armed `if` (or returns early on the
/// test's data) can run no assertion, so the environment branch does not
/// assert on both arms.
#[test]
fn an_environment_arm_that_can_skip_its_assertion_earns_no_credit() -> Result<(), String> {
    for body in [
        "  const x = false;\n  if (process.env.CI) { expect(price(2)).toBe(10); } else if (x) { expect(price(2)).toBe(10); }",
        "  const x = false;\n  if (process.env.CI) { expect(price(2)).toBe(10); } else { if (x) expect(price(2)).toBe(10); }",
        "  const x = false;\n  if (process.env.CI) { expect(price(2)).toBe(10); } else { if (!x) return; expect(price(2)).toBe(10); }",
        "  const x = false;\n  switch (process.platform) { case 'win32': expect(price(2)).toBe(10); break; default: if (x) expect(price(2)).toBe(10); }",
        // A `break` that leaves the arm's own `switch` case skips the assertion.
        "  const x = true;\n  switch (process.platform) { case 'win32': expect(price(2)).toBe(10); break; default: if (x) break; expect(price(2)).toBe(10); }",
        // A table loop whose body can skip its assertion.
        "  const x = false;\n  if (process.env.CI) { for (const [a, b] of [[2, 10]]) { if (x) expect(price(a)).toBe(b); } } else { expect(price(2)).toBe(10); }",
    ] {
        assert_withheld(Flavor::Vitest, body)?;
    }
    assert_withheld(
        Flavor::NodeAssert,
        "  const x = false;\n  if (process.env.CI) { assert.strictEqual(price(2), 6); } else if (x) { assert.strictEqual(price(2), 6); }",
    )
}

/// #18640 controls: each body fails under real Vitest whatever the
/// environment holds, so the credit stays.
#[test]
fn nested_shapes_that_always_assert_keep_credit() -> Result<(), String> {
    for body in [
        // The chain ends in an `else`: one of the three arms runs.
        "  const x = false;\n  if (process.env.CI) { expect(price(2)).toBe(10); } else if (x) { expect(price(2)).toBe(10); } else { expect(price(2)).toBe(10); }",
        // A nested guard that throws fails the test.
        "  const x = true;\n  if (x) { if (process.env.CI) throw new Error('e'); }\n  expect(price(2)).toBe(10);",
        // A `return` in a callback or a nested function leaves that function only.
        "  [1].forEach(() => { if (process.env.CI) return; });\n  expect(price(2)).toBe(10);",
        "  function h() { if (process.env.CI) return; }\n  h();\n  expect(price(2)).toBe(10);",
        // The guard sits in a branch that never runs.
        "  if (false) { if (process.env.CI) return; }\n  expect(price(2)).toBe(10);",
        // A `break` that only leaves an inner `switch` or loop skips nothing after it.
        "  const k = 1;\n  if (process.env.CI) { switch (k) { case 1: console.log(1); break; } expect(price(2)).toBe(10); } else { expect(price(2)).toBe(10); }",
        "  if (process.env.CI) { for (const a of [1, 2]) { if (a) break; } expect(price(2)).toBe(10); } else { expect(price(2)).toBe(10); }",
        // A `try` without a `catch` passes the failure through.
        "  if (process.env.CI) { try { expect(price(2)).toBe(10); } finally { console.log(1); } } else { expect(price(2)).toBe(10); }",
        // A table written in place has rows.
        "  if (process.env.CI) { for (const [a, b] of [[2, 10]]) { expect(price(a)).toBe(b); } } else { expect(price(2)).toBe(10); }",
    ] {
        assert_exposed(Flavor::Vitest, body)?;
    }
    Ok(())
}

/// #22854: six nested conditions around one test made a limitation detail
/// longer than its bound, and every TypeScript finding of the run was lost.
#[test]
fn many_nested_conditions_around_a_test_keep_the_finding() -> Result<(), String> {
    const REGISTRATION: &str = "typescript_conditional_registration";
    let read = |depth: usize| {
        let workspace = Workspace::new(Flavor::Vitest, "")?;
        let open: String = (0..depth)
            .map(|level| {
                format!("if (process.env.RUN_DATABASE_TESTS_{level} === 'true' && process.env.DATABASE_URL_FOR_REPLICA_{level} !== undefined) {{\n")
            })
            .collect();
        write_file(
            &workspace.0,
            "test/m.test.ts",
            &format!(
                "import {{ expect, it }} from 'vitest';\nimport {{ price }} from '../src/m';\n{open}it('p', () => {{ expect(price(2)).toBe(12); }});\n{}",
                "}\n".repeat(depth)
            ),
        )?;
        workspace.reading()
    };
    let few = read(3)?;
    assert!(few.names(REGISTRATION), "{:?}", few.details);
    for depth in [6, 60] {
        let many = read(depth)?;
        assert_eq!(many.class, few.class, "{depth}: {:?}", many.details);
        // The place of the test is kept when the conditions are cut.
        assert!(
            many.details.iter().any(|detail| {
                detail.starts_with(REGISTRATION) && detail.contains("...` at test/m.test.ts:")
            }),
            "{depth}: {:?}",
            many.details
        );
    }
    Ok(())
}
