//! A static method that another module replaces before the test calls it
//! relates to no test of the loading file (#22263).
//!
//! `Def.code(3, 3)` tells `data <= limit` from `data < limit`, so the plain
//! test reads `exposed`. Once a loaded module, a runner setup file or
//! `Reflect.set` has replaced `code`, the same test passes on both versions.
//! Every case runs `ripr check`, the production path.

#![cfg(feature = "lang-typescript")]

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok as git;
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

const OWNER: &str = "export class Def {\n  static code(data: number, limit: number) {\n    return data < limit;\n  }\n  static other() {\n    return 1;\n  }\n}\n";
const DIFF: &str = "diff --git a/src/def.ts b/src/def.ts\n--- a/src/def.ts\n+++ b/src/def.ts\n@@ -1,5 +1,5 @@\n export class Def {\n   static code(data: number, limit: number) {\n-    return data <= limit;\n+    return data < limit;\n   }\n   static other() {\n";

/// A test whose exact assertion tells the two versions apart; `top` holds
/// extra top-level lines and `in_body` runs before the assertion.
fn test_file(top: &str, in_body: &str) -> String {
    format!(
        "import {{ beforeEach, expect, test, vi }} from 'vitest';\nimport {{ Def }} from '../src/def';\n{top}\ntest('at the limit', () => {{\n  {in_body}\n  expect(Def.code(3, 3)).toBe(false);\n}});\n"
    )
}

/// The class and the related-test count of the finding for `code`.
fn verdict(label: &str, test: &str, extra: &[(&str, &str)]) -> Result<(String, usize), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-loaded-static-write-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/def.ts", OWNER)?;
    write_file(root, "change.diff", DIFF)?;
    write_file(root, "tests/def.test.ts", test)?;
    for (relative, contents) in extra {
        write_file(root, relative, contents)?;
    }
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
    let finding = report["findings"]
        .as_array()
        .and_then(|findings| findings.first())
        .ok_or_else(|| format!("{label}: no finding in {report}"))?;
    Ok((
        finding["classification"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        finding["related_tests"].as_array().map_or(0, Vec::len),
    ))
}

const WRITER: &str = "import { Def } from '../src/def';\nDef.code = () => false;\n";
const SETUP_CONFIG: &str = "import { defineConfig } from 'vitest/config';\nexport default defineConfig({ test: { setupFiles: ['./tests/setup.ts'] } });\n";

fn assert_withheld(label: &str, test: &str, extra: &[(&str, &str)]) -> Result<(), String> {
    let (class, related) = verdict(label, test, extra)?;
    assert_ne!(class, "exposed", "{label}");
    assert_eq!(related, 0, "{label}");
    Ok(())
}

#[test]
fn a_static_method_a_loaded_module_replaces_is_not_credited() -> Result<(), String> {
    for (label, writer) in [
        ("assignment", WRITER),
        (
            "renamed import",
            "import { Def as D } from '../src/def';\n(D as any)['code'] = () => false;\n",
        ),
        (
            "namespace import in a hook",
            "import * as lib from '../src/def';\nbeforeEach(() => {\n  Reflect.set(lib.Def, 'code', () => false);\n});\n",
        ),
        (
            "Object.assign",
            "import { Def } from '../src/def';\nObject.assign(Def, { code: () => false });\n",
        ),
        (
            "Object.defineProperty",
            "import { Def } from '../src/def';\nObject.defineProperty(Def, 'code', { value: () => false });\n",
        ),
        (
            "member of an awaited import",
            "(await import('../src/def')).Def.code = () => false;\n",
        ),
        (
            "spy",
            "import { vi } from 'vitest';\nimport { Def } from '../src/def';\nvi.spyOn(Def, 'code').mockReturnValue(false);\n",
        ),
    ] {
        assert_withheld(
            label,
            &test_file("import './writer';", ""),
            &[("tests/writer.ts", writer)],
        )?;
    }
    Ok(())
}

#[test]
fn a_static_method_a_setup_file_replaces_is_not_credited() -> Result<(), String> {
    assert_withheld(
        "setup file",
        &test_file("", ""),
        &[
            ("vitest.config.ts", SETUP_CONFIG),
            ("tests/setup.ts", WRITER),
        ],
    )?;
    assert_withheld(
        "module a setup file loads",
        &test_file("", ""),
        &[
            ("vitest.config.ts", SETUP_CONFIG),
            ("tests/setup.ts", "import './writer';\n"),
            ("tests/writer.ts", WRITER),
        ],
    )
}

#[test]
fn a_static_method_the_test_file_replaces_by_key_is_not_credited() -> Result<(), String> {
    let set = "Reflect.set(Def, 'code', () => false);";
    let define = "Object.defineProperty(Def, 'code', { value: () => false });";
    for write in [set, define] {
        assert_withheld(write, &test_file("", write), &[])?;
        let hook = format!("beforeEach(() => {{\n  {write}\n}});");
        assert_withheld(&hook, &test_file(&hook, ""), &[])?;
    }
    Ok(())
}

/// A label, the test file and the extra files of one workspace.
type Case<'a> = (&'a str, &'a str, Vec<(&'a str, &'a str)>);

/// Each control writes something the asserted call never runs.
#[test]
fn a_write_that_cannot_reach_the_static_call_keeps_the_credit() -> Result<(), String> {
    let load = test_file("import './writer';", "");
    let plain = test_file("", "");
    let elsewhere = "export const state = { code: 0 };\n";
    // The same key set on another object, in a hook, at the top level and in
    // the test body, close to the name of the method.
    let other_target = test_file(
        "const data: any = {};\nReflect.set(data, 'code', 1);\nbeforeEach(() => {\n  Reflect.set(globalThis, 'code', 1);\n});",
        "Reflect.set(data, 'other', 'code');",
    );
    let cases: [Case; 11] = [
        ("the same key of another object", &other_target, vec![]),
        (
            "the same member of a default import",
            &load,
            vec![
                (
                    "src/store.ts",
                    "const store = { code: 0 };\nexport default store;\n",
                ),
                (
                    "tests/writer.ts",
                    "import store from '../src/store';\nstore.code = 1;\n",
                ),
            ],
        ),
        (
            "a string replace",
            &load,
            vec![(
                "tests/writer.ts",
                "import { Def } from '../src/def';\nexport const text = 'a'.replace(String(Def), 'code').replace(Def as any, 'code');\n",
            )],
        ),
        ("nothing replaced", &plain, vec![]),
        (
            "writer not loaded",
            &plain,
            vec![("tests/writer.ts", WRITER)],
        ),
        (
            "another member",
            &load,
            vec![(
                "tests/writer.ts",
                "import { Def } from '../src/def';\nDef.other = () => 2;\n",
            )],
        ),
        (
            "the same member of another object",
            &load,
            vec![
                ("src/state.ts", elsewhere),
                (
                    "tests/writer.ts",
                    "import { state } from '../src/state';\nstate.code = 1;\n",
                ),
            ],
        ),
        (
            "a class of the same name in another module",
            &load,
            vec![
                (
                    "src/other.ts",
                    "export class Def {\n  static code() {\n    return 1;\n  }\n}\n",
                ),
                (
                    "tests/writer.ts",
                    "import { Def } from '../src/other';\nDef.code = () => 2;\n",
                ),
            ],
        ),
        (
            "a member read",
            &load,
            vec![(
                "tests/writer.ts",
                "import { Def } from '../src/def';\nexport const code = Def.code;\n",
            )],
        ),
        (
            "setup file of another directory",
            &plain,
            vec![
                (
                    "other/vitest.config.ts",
                    "export default { test: { setupFiles: ['./setup.ts'] } };\n",
                ),
                (
                    "other/setup.ts",
                    "import { Def } from '../src/def';\nDef.code = () => false;\n",
                ),
            ],
        ),
        (
            "setup file that replaces nothing",
            &plain,
            vec![
                ("vitest.config.ts", SETUP_CONFIG),
                ("tests/setup.ts", "import '../src/def';\n"),
            ],
        ),
    ];
    for (label, test, extra) in cases {
        assert_eq!(
            verdict(label, test, &extra)?,
            ("exposed".to_string(), 1),
            "{label}"
        );
    }
    Ok(())
}

/// The class as the default export of its module. The files replace the plain
/// workspace's `src/def.ts` and `change.diff`.
fn default_export_verdict(label: &str, extra: &[(&str, &str)]) -> Result<(String, usize), String> {
    let owner = OWNER.replace("export class", "export default class");
    let diff = DIFF.replace("export class", "export default class");
    let test = test_file("import './writer';", "").replace("{ Def }", "Def");
    let mut files = vec![
        ("src/def.ts", owner.as_str()),
        ("change.diff", diff.as_str()),
    ];
    files.extend_from_slice(extra);
    verdict(label, &test, &files)
}

/// A forwarding module whose load is a template literal is followed; one that
/// is computed may lead to the class.
#[test]
fn a_class_forwarded_through_a_dynamic_load_is_replaced() -> Result<(), String> {
    for barrel in [
        "export const { Def } = require(`../src/def`);\n",
        "const path = '../src/def';\nexport const { Def } = await import(path);\n",
        "export const { Def } = await vi.importActual('../src/def');\n",
    ] {
        assert_withheld(
            barrel,
            &test_file("import './writer';", ""),
            &[
                ("tests/barrel.ts", barrel),
                (
                    "tests/writer.ts",
                    "import { Def } from './barrel';\nDef.code = () => false;\n",
                ),
            ],
        )?;
    }
    Ok(())
}

/// A default import names no export, so the write counts only when its module
/// leads to the class.
#[test]
fn a_default_import_replaces_the_class_its_module_leads_to() -> Result<(), String> {
    let own = "import D from '../src/def';\nD.code = () => false;\n";
    let barrel = "import D from '../src/barrel';\nD.code = () => false;\n";
    let required = "const D = require('../src/def');\nReflect.set(D, 'code', () => false);\n";
    let import_required = "import D = require('../src/def');\nD.code = () => false;\n";
    let forward = "export { default } from './def';\n";
    for (label, extra) in [
        ("own module", vec![("tests/writer.ts", own)]),
        ("a renamed require", vec![("tests/writer.ts", required)]),
        (
            "a renamed import require",
            vec![("tests/writer.ts", import_required)],
        ),
        (
            "through a barrel",
            vec![("src/barrel.ts", forward), ("tests/writer.ts", barrel)],
        ),
    ] {
        let (class, related) = default_export_verdict(label, &extra)?;
        assert_ne!(class, "exposed", "{label}");
        assert_eq!(related, 0, "{label}");
    }
    for replace in [
        "const D = require('../src/def');\nReflect.set(D, 'code', () => false);",
        "import * as lib from '../src/def';\nReflect.set(lib.default, 'code', () => false);",
    ] {
        let test = test_file(replace, "").replace("{ Def }", "Def");
        let owner = OWNER.replace("export class", "export default class");
        let diff = DIFF.replace("export class", "export default class");
        assert_withheld(
            replace,
            &test,
            &[
                ("src/def.ts", owner.as_str()),
                ("change.diff", diff.as_str()),
            ],
        )?;
    }
    // Another module's default, written in the test file itself.
    for write in [
        "import store from '../src/store';\nReflect.set(store, 'code', 1);",
        "import * as lib from '../src/store';\nReflect.set(lib.default, 'code', 1);",
    ] {
        let test = test_file(write, "").replace("{ Def }", "Def");
        let owner = OWNER.replace("export class", "export default class");
        let diff = DIFF.replace("export class", "export default class");
        let extra = [
            ("src/def.ts", owner.as_str()),
            ("change.diff", diff.as_str()),
            (
                "src/store.ts",
                "const store = { code: 0 };\nexport default store;\n",
            ),
        ];
        assert_eq!(
            verdict(write, &test, &extra)?,
            ("exposed".to_string(), 1),
            "{write}"
        );
    }
    let store = "const store = { code: 0 };\nexport default store;\n";
    for (label, writer) in [
        (
            "another module's default",
            "import store from '../src/store';\nstore.code = 1;\n",
        ),
        (
            "another module as a whole",
            "const store = require('../src/store');\nstore.code = 1;\n",
        ),
        (
            "the namespace of the class's module",
            "import * as lib from '../src/def';\nReflect.set(lib, 'code', 1);\n",
        ),
        ("a package", "import axios from 'axios';\naxios.code = 1;\n"),
    ] {
        assert_eq!(
            default_export_verdict(
                label,
                &[("src/store.ts", store), ("tests/writer.ts", writer)]
            )?,
            ("exposed".to_string(), 1),
            "{label}"
        );
    }
    Ok(())
}

/// The writer's exported name is not a local name of the test file: `Backup`
/// is replaced, and the test calls `Def` under that name.
#[test]
fn a_replaced_class_is_not_taken_for_an_alias_of_the_test_file() -> Result<(), String> {
    let owner =
        format!("{OWNER}export class Backup {{\n  static code() {{\n    return 2;\n  }}\n}}\n");
    let test = test_file("import './writer';", "")
        .replace("{ Def }", "{ Def as Backup }")
        .replace("Def.code", "Backup.code");
    let writer = "import { Backup } from '../src/def';\nBackup.code = () => 3;\n";
    assert_eq!(
        verdict(
            "alias of the test file",
            &test,
            &[("src/def.ts", owner.as_str()), ("tests/writer.ts", writer)],
        )?,
        ("exposed".to_string(), 1)
    );
    let replaced = "import { Def } from '../src/def';\nDef.code = () => false;\n";
    assert_withheld(
        "the aliased class itself",
        &test,
        &[
            ("src/def.ts", owner.as_str()),
            ("tests/writer.ts", replaced),
        ],
    )
}

/// Two changed classes share a name: only the one the writer imports is
/// replaced.
#[test]
fn a_changed_class_of_the_same_name_keeps_its_credit() -> Result<(), String> {
    let other_diff = DIFF.replace("src/def.ts", "src/other.ts");
    let diff = format!("{DIFF}{other_diff}");
    let writer = "import { Def } from '../src/other';\nDef.code = () => false;\n";
    assert_eq!(
        verdict(
            "same name, other file",
            &test_file("import './writer';", ""),
            &[
                ("src/other.ts", OWNER),
                ("change.diff", diff.as_str()),
                ("tests/writer.ts", writer),
            ],
        )?,
        ("exposed".to_string(), 1)
    );
    Ok(())
}

/// The config names `./tests/setup.js`, which the committed `setup.ts`
/// answers. An untracked `setup.js` beside it is not part of the committed
/// snapshot, so the replacement in `setup.ts` still counts.
#[test]
fn an_untracked_setup_file_does_not_hide_a_committed_one() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-loaded-static-untracked-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    git(root, &["init", "-q", "--initial-branch=main"])?;
    git(root, &["config", "user.email", "loaded-static@t.st"])?;
    git(root, &["config", "user.name", "loaded-static"])?;
    git(root, &["config", "commit.gpgsign", "false"])?;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "src/def.ts",
        &OWNER.replace("data < limit", "data <= limit"),
    )?;
    write_file(root, "tests/def.test.ts", &test_file("", ""))?;
    write_file(
        root,
        "vitest.config.ts",
        &SETUP_CONFIG.replace("setup.ts", "setup.js"),
    )?;
    write_file(root, "tests/setup.ts", WRITER)?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "base"])?;
    write_file(root, "src/def.ts", OWNER)?;
    git(root, &["commit", "-q", "-a", "-m", "change"])?;
    write_file(root, "tests/setup.js", "export {};\n")?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--base", "HEAD~1"])
        .args(["--committed", "--root"])
        .arg(root)
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("check output is not JSON: {error}"))?;
    let finding = &report["findings"][0];
    assert!(finding["classification"].is_string(), "{report}");
    assert_ne!(finding["classification"], "exposed", "{finding}");
    Ok(())
}
