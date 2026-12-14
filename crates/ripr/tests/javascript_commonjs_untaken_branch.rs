//! RIPR-SPEC-0243 / #17977: a CommonJS test file (`const x = require('..')`
//! at file level) and a CommonJS owner module (`module.exports = { price }`)
//! read like their ES-module spellings in the untaken-branch reader. A branch
//! no test call enters is not credited, and a branch some call can enter
//! keeps its credit.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The owner after the edit: the changed line is the `q > 100` arm.
const OWNER: &str =
    "function price(q) {\n  if (q > 100) {\n    return q * 4;\n  }\n  return q * 2;\n}\n";
const DIFF: &str = "diff --git a/lib/calc.js b/lib/calc.js\n--- a/lib/calc.js\n+++ b/lib/calc.js\n@@ -1,6 +1,6 @@\n function price(q) {\n   if (q > 100) {\n-    return q * 3;\n+    return q * 4;\n   }\n   return q * 2;\n }\n";
const RUNNER: &str = "const test = require('node:test');\nconst assert = require('node:assert');\n";
const ESM_RUNNER: &str = "import test from 'node:test';\nimport assert from 'node:assert';\n";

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

impl Workspace {
    /// `exports` is the owner module's text after the `price` declaration;
    /// `test_file` is the whole test file.
    fn new(package: &str, exports: &str, test_file: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
        let root = parent.join(format!(
            "ripr-js-commonjs-untaken-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
        let workspace = Self(root);
        let root = &workspace.0;
        write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
        write_file(root, "package.json", package)?;
        write_file(root, "lib/calc.js", &format!("{OWNER}{exports}"))?;
        write_file(root, "test/calc.test.js", test_file)?;
        write_file(root, "change.diff", DIFF)?;
        Ok(workspace)
    }

    fn finding(&self) -> Result<Value, String> {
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
        // Fixture construction: the changed statement is the arm's return on
        // line 3 of the owner, and the test relates to `price` with an exact
        // assertion.
        assert_eq!(finding["probe"]["file"], "lib/calc.js", "{finding}");
        assert_eq!(finding["probe"]["line"], 3, "{finding}");
        assert_eq!(
            finding["related_tests"][0]["oracle_strength"], "strong",
            "extraction still sees an exact assertion: {finding}"
        );
        Ok(finding.clone())
    }

    fn class(&self) -> Result<String, String> {
        let finding = self.finding()?;
        finding["classification"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("missing class: {finding}"))
    }
}

const COMMONJS: &str = r#"{"name":"calc","version":"1.0.0","scripts":{"test":"node --test"}}"#;
const ESM: &str = r#"{"name":"calc","version":"1.0.0","type":"module"}"#;

fn commonjs_class(exports: &str, bindings: &str, body: &str) -> Result<String, String> {
    let test_file = format!("{RUNNER}{bindings}test('p', () => {{\n{body}\n}});\n");
    Workspace::new(COMMONJS, exports, &test_file)?.class()
}

fn esm_class(exports: &str, bindings: &str, body: &str) -> Result<String, String> {
    let test_file = format!("{ESM_RUNNER}{bindings}test('p', () => {{\n{body}\n}});\n");
    Workspace::new(ESM, exports, &test_file)?.class()
}

const DESTRUCTURED: &str = "const { price } = require('../lib/calc');\n";
const NAMESPACE: &str = "const calc = require('../lib/calc');\n";

// #17346. Assertion syntax alone cannot establish a runner.
#[test]
fn observed_assertions_use_the_same_family_label_in_both_views() -> Result<(), String> {
    let node = format!(
        "{RUNNER}{DESTRUCTURED}test('price', () => {{ assert.strictEqual(price(200), 600); }});\n"
    );
    let vitest = "import { test, expect } from 'vitest';\nimport { price } from '../lib/calc';\ntest('cost', () => { expect(price(200)).toBe(600); });\n";
    for (first, second, label) in [
        (node.as_str(), None, "related `assert.*` evidence"),
        (vitest, None, "related Jest/Vitest evidence"),
        (node.as_str(), Some(vitest), "related assertion evidence"),
        (vitest, Some(node.as_str()), "related assertion evidence"),
    ] {
        let workspace = Workspace::new(COMMONJS, "module.exports = { price };\n", first)?;
        if let Some(test) = second {
            write_file(&workspace.0, "test/z.test.js", test)?;
        }
        let finding = workspace.finding()?;
        assert_eq!(finding["classification"], "exposed");
        for view in ["preview_actionability", "typescript_preview_card"] {
            let why = finding[view]["why_not_actionable"]
                .as_str()
                .ok_or_else(|| format!("missing {view} explanation"))?;
            assert!(why.starts_with(label), "{view}: {why}");
        }
    }
    Ok(())
}

#[test]
fn a_commonjs_test_that_never_enters_the_branch_is_not_credited() -> Result<(), String> {
    for (name, exports, bindings, body) in [
        (
            "destructured require, object export",
            "module.exports = { price };\n",
            DESTRUCTURED,
            "  assert.strictEqual(price(2), 4);",
        ),
        (
            "namespace require",
            "module.exports = { price };\n",
            NAMESPACE,
            "  assert.strictEqual(calc.price(2), 4);",
        ),
        (
            "exports member",
            "exports.price = price;\n",
            DESTRUCTURED,
            "  assert.strictEqual(price(2), 4);",
        ),
        (
            "module.exports member",
            "module.exports.price = price;\n",
            DESTRUCTURED,
            "  assert.strictEqual(price(2), 4);",
        ),
    ] {
        assert_eq!(
            commonjs_class(exports, bindings, body)?,
            "reachable_unrevealed",
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn a_commonjs_test_that_enters_the_branch_keeps_exposed() -> Result<(), String> {
    for (name, exports, bindings, body) in [
        (
            "destructured require",
            "module.exports = { price };\n",
            DESTRUCTURED,
            "  assert.strictEqual(price(200), 600);",
        ),
        (
            "namespace require",
            "module.exports = { price };\n",
            NAMESPACE,
            "  assert.strictEqual(calc.price(200), 600);",
        ),
        (
            "second call enters",
            "exports.price = price;\n",
            DESTRUCTURED,
            "  assert.strictEqual(price(2), 4);\n  assert.strictEqual(price(101), 303);",
        ),
    ] {
        assert_eq!(
            commonjs_class(exports, bindings, body)?,
            "exposed",
            "{name}"
        );
    }
    Ok(())
}

/// A loader call that is not a plain file-level binding can still feed the
/// owner an entering input, so the reader keeps refusing and the verdict
/// stays.
#[test]
fn a_require_that_is_not_a_plain_file_level_binding_keeps_exposed() -> Result<(), String> {
    for (name, bindings, body) in [
        (
            "file-level computed call through the namespace",
            "const calc = require('../lib/calc');\nconst big = calc[Object.keys(calc)[0]](200);\n",
            "  assert.strictEqual(calc.price(2), 4);\n  assert.strictEqual(big, 600);",
        ),
        (
            "require inside a hook",
            "const { price } = require('../lib/calc');\nlet seen;\ntest.beforeEach(() => {\n  seen = require('../lib/calc').price(200);\n});\n",
            "  assert.strictEqual(price(2), 4);\n  assert.strictEqual(seen, 600);",
        ),
        (
            "computed call through the namespace in the body",
            NAMESPACE,
            "  assert.strictEqual(calc.price(2), 4);\n  assert.strictEqual(Object.values(calc)[0](200), 600);",
        ),
        (
            "computed require in the body",
            DESTRUCTURED,
            "  assert.strictEqual(price(2), 4);\n  assert.strictEqual(require('../lib/calc')['pri' + 'ce'](200), 600);",
        ),
    ] {
        assert_eq!(
            commonjs_class("module.exports = { price };\n", bindings, body)?,
            "exposed",
            "{name}"
        );
    }
    Ok(())
}

/// Only a statement that exports the owner under its own name is skipped by
/// the owner-named-once count. A sibling caller, a wrapping export or a
/// renamed export can re-enter the owner with another input.
#[test]
fn an_owner_module_that_uses_the_owner_again_keeps_exposed() -> Result<(), String> {
    for (name, exports, bindings, body) in [
        (
            "sibling caller",
            "function bulk() {\n  return price(200);\n}\nmodule.exports = { price, bulk };\n",
            "const { price, bulk } = require('../lib/calc');\n",
            "  assert.strictEqual(price(2), 4);\n  assert.strictEqual(bulk(), 600);",
        ),
        (
            "export wraps the owner",
            "module.exports = { price, bulk: () => price(200) };\n",
            NAMESPACE,
            "  assert.strictEqual(calc.price(2), 4);\n  assert.strictEqual(calc.bulk(), 600);",
        ),
        (
            "renamed member",
            "module.exports = { price, cost: price };\n",
            NAMESPACE,
            "  assert.strictEqual(calc.price(2), 4);\n  assert.strictEqual(calc.cost(200), 600);",
        ),
    ] {
        assert_eq!(
            commonjs_class(exports, bindings, body)?,
            "exposed",
            "{name}"
        );
    }
    Ok(())
}

/// The same export statements in an ES module: `export { price }` and
/// `export default price` read like `export function price`.
#[test]
fn an_es_module_export_statement_reads_like_the_export_keyword() -> Result<(), String> {
    let named = "import { price } from '../lib/calc.js';\n";
    let default = "import price from '../lib/calc.js';\n";
    let untaken = "  assert.strictEqual(price(2), 4);";
    let entered = "  assert.strictEqual(price(200), 600);";
    assert_eq!(
        esm_class("export { price };\n", named, untaken)?,
        "reachable_unrevealed"
    );
    assert_eq!(
        esm_class("export default price;\n", default, untaken)?,
        "reachable_unrevealed"
    );
    assert_eq!(esm_class("export { price };\n", named, entered)?, "exposed");
    assert_eq!(
        esm_class("export default price;\n", default, entered)?,
        "exposed"
    );
    // A renamed export gives the owner a second name the test can call.
    assert_eq!(
        esm_class(
            "export { price, price as cost };\n",
            "import * as calc from '../lib/calc.js';\n",
            "  assert.strictEqual(calc.price(2), 4);\n  assert.strictEqual(calc.cost(200), 600);",
        )?,
        "exposed"
    );
    Ok(())
}
