//! A prototype method that a module the test loads replaces relates to no
//! test of the loading file (#18873).
//!
//! `plugin.ts` imports `Cart` and assigns `Cart.prototype.first`. A test file
//! that loads the plugin calls the patch, never the method body the class
//! declares, so an exact assertion on `cart.first()` there cannot notice a
//! change to that body. Before, the relation ignored writes outside the
//! declaring file and the test file, and the finding read `exposed`. Every
//! case runs `ripr check`, the production path.

#![cfg(feature = "lang-typescript")]

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;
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

const OWNER: &str = "export class Cart {\n  list: string[];\n  constructor(list: string[]) {\n    this.list = list;\n  }\n  first() {\n    return this.list[1];\n  }\n  last() {\n    return this.list[this.list.length - 1];\n  }\n}\n";
const DIFF: &str = "diff --git a/src/cart.ts b/src/cart.ts\n--- a/src/cart.ts\n+++ b/src/cart.ts\n@@ -4,7 +4,7 @@\n     this.list = list;\n   }\n   first() {\n-    return this.list[0];\n+    return this.list[1];\n   }\n   last() {\n     return this.list[this.list.length - 1];\n";

/// A test whose exact assertion observes `first()`; `loads` are extra
/// top-level lines and `in_body` runs before the assertion.
fn test_file(loads: &str, in_body: &str) -> String {
    format!(
        "import {{ expect, test }} from 'vitest';\nimport {{ Cart }} from '../src/cart';\n{loads}\ntest('first returns the first entry', () => {{\n  {in_body}\n  const cart = new Cart(['a', 'b']);\n  expect(cart.first()).toBe('a');\n}});\n"
    )
}

/// The `first` finding of a check over `OWNER`, the test file `test` and the
/// `extra` workspace files.
fn first_finding(label: &str, test: &str, extra: &[(&str, &str)]) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-loaded-prototype-write-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/cart.ts", OWNER)?;
    write_file(root, "tests/cart.test.ts", test)?;
    for (relative, contents) in extra {
        write_file(root, relative, contents)?;
    }
    write_file(root, "change.diff", DIFF)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{label}: run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{label}: ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{label}: check output is not JSON: {error}"))?;
    report["findings"]
        .as_array()
        .and_then(|findings| {
            findings.iter().find(|finding| {
                finding["probe"]["owner"]
                    .as_str()
                    .is_some_and(|owner| owner.ends_with("first"))
            })
        })
        .cloned()
        .ok_or_else(|| format!("{label}: no finding for `first` in {report}"))
}

fn related_count(finding: &Value) -> usize {
    finding["related_tests"].as_array().map_or(0, Vec::len)
}

/// A label, the test file and the extra workspace files of one case.
type Case = (&'static str, String, Vec<(&'static str, &'static str)>);

const PLUGIN: &str = "import { Cart } from './cart';\nCart.prototype.first = function patchedFirst() {\n  return 'a';\n};\n";

/// The fixture itself: without a loaded patch the exact assertion grips the
/// changed method. Every withheld case below differs from this one only by
/// the load or the write it names.
#[test]
fn an_unpatched_method_is_exposed() -> Result<(), String> {
    let finding = first_finding("unpatched", &test_file("", ""), &[])?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    assert_eq!(related_count(&finding), 1, "{finding}");
    Ok(())
}

#[test]
fn a_patch_in_a_loaded_module_withholds_the_relation() -> Result<(), String> {
    let helper = "import '../src/plugin';\nexport const ready = true;\n";
    let nested_require = "export function install() {\n  const { Cart } = require('./cart');\n  Cart.prototype.first = () => 'a';\n}\n";
    let write_before_require = "function patch() {\n  Cart.prototype.first = () => 'a';\n}\nexport function install() {\n  var { Cart } = require('./cart');\n  patch();\n}\n";
    let cases: [Case; 7] = [
        (
            "side-effect import",
            test_file("import '../src/plugin';", ""),
            vec![("src/plugin.ts", PLUGIN)],
        ),
        (
            "require in the test body",
            test_file("", "require('../src/plugin');"),
            vec![("src/plugin.ts", PLUGIN)],
        ),
        (
            "dynamic import in the test body",
            test_file("", "void import('../src/plugin');"),
            vec![("src/plugin.ts", PLUGIN)],
        ),
        (
            "through a helper",
            test_file("import { ready } from './helper';\nvoid ready;", ""),
            vec![("src/plugin.ts", PLUGIN), ("tests/helper.ts", helper)],
        ),
        (
            "class bound by a require inside the patching function",
            test_file("import '../src/plugin';", ""),
            vec![("src/plugin.ts", nested_require)],
        ),
        (
            "write placed before the require that binds the class (#19415)",
            test_file("import '../src/plugin';", ""),
            vec![("src/plugin.ts", write_before_require)],
        ),
        (
            "re-exported by an index",
            test_file("import '../src/plugins';", ""),
            vec![
                ("src/plugin.ts", PLUGIN),
                ("src/plugins/index.ts", "export * from '../plugin';\n"),
            ],
        ),
    ];
    for (label, test, extra) in cases {
        let finding = first_finding(label, &test, &extra)?;
        assert_ne!(finding["classification"], "exposed", "{label}: {finding}");
        assert_eq!(related_count(&finding), 0, "{label}: {finding}");
    }
    Ok(())
}

#[test]
fn each_literal_prototype_write_form_withholds_the_relation() -> Result<(), String> {
    for (label, write) in [
        ("bracket key", "Cart.prototype['first'] = () => 'a';"),
        ("compound", "Cart.prototype.first ||= () => 'a';"),
        (
            "cast receiver",
            "(Cart.prototype as any).first = () => 'a';",
        ),
        (
            "Object.assign",
            "Object.assign(Cart.prototype, { first() { return 'a'; } });",
        ),
        (
            "Object.defineProperty",
            "Object.defineProperty(Cart.prototype, 'first', { value: () => 'a' });",
        ),
        (
            "inside a function",
            "export function install() {\n  Cart.prototype.first = () => 'a';\n}",
        ),
    ] {
        let plugin = format!("import {{ Cart }} from './cart';\n{write}\n");
        let finding = first_finding(
            label,
            &test_file("import '../src/plugin';", ""),
            &[("src/plugin.ts", &plugin)],
        )?;
        assert_ne!(finding["classification"], "exposed", "{label}: {finding}");
        assert_eq!(related_count(&finding), 0, "{label}: {finding}");
    }
    Ok(())
}

/// A Yarn Berry distribution-shaped `.cjs` patch loaded through a
/// unicode-escaped path must still be followed by the prototype writer even
/// when owner extraction would otherwise content-skip the bundle (#21585).
#[test]
fn a_content_skipped_yarn_patch_loaded_by_test_withholds_the_relation() -> Result<(), String> {
    fn yarn_patch_bundle(distribution_shaped: bool) -> String {
        let mut source = String::from(
            "var proto=Object.prototype;var loader=typeof require;\n\
             const packages = [\"@yarnpkg/a\",\"@yarnpkg/b\",\"@yarnpkg/c\",\"@yarnpkg/d\",\
             \"@yarnpkg/e\",\"@yarnpkg/f\",\"@yarnpkg/g\",\"@yarnpkg/h\"];\n\
             const { Cart } = require('../../src/cart');\n\
             Cart.prototype.first = function patchedFirst() { return 'a'; };\n",
        );
        if distribution_shaped {
            while source.len() < 250_000 {
                source.push_str("/* pad */\n");
            }
            while source.len() > 250_000 {
                source.pop();
            }
        }
        source
    }
    let load = "import '../.yar\\u006e/plugins/patch.cjs';\n";
    let finding = first_finding(
        "distribution-shaped yarn patch",
        &test_file(load, ""),
        &[
            (".yarn/plugins/patch.cjs", &yarn_patch_bundle(true)),
            (
                "package.json",
                "{\"name\":\"yarn-patch-fixture\",\"private\":true}\n",
            ),
        ],
    )?;
    assert_ne!(finding["classification"], "exposed", "{finding}");
    assert_eq!(related_count(&finding), 0, "{finding}");
    Ok(())
}

/// The rule names one member on one imported prototype in one loaded module.
/// Each control keeps a patch in the workspace that cannot reach the
/// asserted call, and the finding stays exposed.
#[test]
fn a_patch_that_cannot_reach_the_call_keeps_the_relation() -> Result<(), String> {
    let other_member = "import { Cart } from './cart';\nCart.prototype.last = function patchedLast() {\n  return 'a';\n};\n";
    let own_class = "import { Cart } from './cart';\nexport class Basket extends Cart {}\nclass Local {\n  first() {\n    return 1;\n  }\n}\nLocal.prototype.first = () => 2;\nexport const local = new Local();\n";
    let cases: [Case; 3] = [
        (
            "another member",
            test_file("import '../src/plugin';", ""),
            vec![("src/plugin.ts", other_member)],
        ),
        (
            "plugin not loaded by the test file",
            test_file("", ""),
            vec![("src/plugin.ts", PLUGIN)],
        ),
        (
            "a class the module declares itself",
            test_file("import '../src/plugin';", ""),
            vec![("src/plugin.ts", own_class)],
        ),
    ];
    for (label, test, extra) in cases {
        let finding = first_finding(label, &test, &extra)?;
        assert_eq!(finding["classification"], "exposed", "{label}: {finding}");
        assert_eq!(related_count(&finding), 1, "{label}: {finding}");
    }
    Ok(())
}

/// Committed-history analysis reads the committed snapshot. An untracked
/// module on disk at the path a committed test loads is not part of it, so
/// it neither resolves nor is read, and the committed result stands. With
/// `--worktree` the same file is part of the analyzed tree and withholds.
#[test]
fn an_untracked_module_does_not_change_a_committed_history_result() -> Result<(), String> {
    // The committed test loads a module that no commit holds.
    untracked_writer_is_read_by_the_worktree_only("import '../src/extra';", "src/extra.ts")
}

/// The test loads `../src/plugin.js`. The committed `src/plugin.ts` answers
/// that specifier in the committed snapshot; an untracked `src/plugin.js`
/// beside it is the exact path and shadows it on disk only.
#[test]
fn an_untracked_candidate_does_not_shadow_a_committed_one() -> Result<(), String> {
    untracked_writer_is_read_by_the_worktree_only("import '../src/plugin.js';", "src/plugin.js")
}

/// Commits a test with `load` and a `src/plugin.ts` that writes another
/// member, then leaves a writer of `first` untracked at `untracked`.
/// `--committed` must keep the relation and `--worktree` must withhold it.
fn untracked_writer_is_read_by_the_worktree_only(
    load: &str,
    untracked: &str,
) -> Result<(), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-loaded-prototype-untracked-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    fixture_git_ok(root, &["init", "-q", "--initial-branch=main"])?;
    fixture_git_ok(root, &["config", "user.email", "loaded-prototype@t.st"])?;
    fixture_git_ok(root, &["config", "user.name", "loaded-prototype"])?;
    fixture_git_ok(root, &["config", "commit.gpgsign", "false"])?;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/cart.ts", &OWNER.replace("list[1]", "list[0]"))?;
    write_file(root, "tests/cart.test.ts", &test_file(load, ""))?;
    // A committed writer of another member, which the test does not load,
    // keeps the pass past its no-writer early return.
    write_file(
        root,
        "src/plugin.ts",
        "import { Cart } from './cart';\nCart.prototype.last = () => 'z';\n",
    )?;
    fixture_git_ok(root, &["add", "-A"])?;
    fixture_git_ok(root, &["commit", "-q", "-m", "base"])?;
    write_file(root, "src/cart.ts", OWNER)?;
    fixture_git_ok(root, &["commit", "-q", "-a", "-m", "change"])?;
    write_file(
        root,
        untracked,
        "import { Cart } from './cart';\nCart.prototype.first = () => 'a';\n",
    )?;

    let check = |mode: &str| -> Result<Value, String> {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(root)
            .args(["check", "--quiet", "--format", "json", "--base", "HEAD~1"])
            .arg(mode)
            .arg("--root")
            .arg(root)
            .output()
            .map_err(|error| format!("{mode}: run ripr: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "{mode}: ripr check exited with {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let report: Value = serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("{mode}: check output is not JSON: {error}"))?;
        report["findings"]
            .as_array()
            .and_then(|findings| findings.first())
            .cloned()
            .ok_or_else(|| format!("{mode}: no finding in {report}"))
    };

    let committed = check("--committed")?;
    assert_eq!(committed["classification"], "exposed", "{committed}");
    assert_eq!(related_count(&committed), 1, "{committed}");

    let worktree = check("--worktree")?;
    assert_ne!(worktree["classification"], "exposed", "{worktree}");
    assert_eq!(related_count(&worktree), 0, "{worktree}");
    Ok(())
}
