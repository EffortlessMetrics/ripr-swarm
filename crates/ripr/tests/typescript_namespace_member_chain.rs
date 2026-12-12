//! RIPR-SPEC-0243 / #18086: a call through `export * as ns` links
//! (`z.util.fn()`, `z.core.util.fn()`) relates to the owner only when every
//! link resolves through an actual namespace re-export to the module that
//! declares the called name. Each case runs the built binary over a real
//! workspace.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "export function isPlainObject(o: unknown): boolean {\n  if (typeof o !== 'object' || o === null) return false;\n  return Object.getPrototypeOf(o) === Object.prototype;\n}\n";
const OTHER: &str =
    "export function isPlainObject(o: unknown): boolean {\n  return typeof o === 'object';\n}\n";
const DIFF: &str = "diff --git a/src/core/util.ts b/src/core/util.ts\n--- a/src/core/util.ts\n+++ b/src/core/util.ts\n@@ -1,4 +1,4 @@\n export function isPlainObject(o: unknown): boolean {\n   if (typeof o !== 'object' || o === null) return false;\n-  return Object.getPrototypeOf(o) === Object.prototype;\n+  return Object.getPrototypeOf(o) !== Object.prototype;\n }\n";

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

/// `files` are written beside the owner (`src/core/util.ts`), the same-named
/// decoy (`src/other/util.ts`) and a one-test `test/util.test.ts` whose body
/// is `body`; the workspace is checked against a diff of the owner.
fn classify(files: &[(&str, &str)], body: &str, label: &str) -> Result<Value, String> {
    let owner = Owner {
        path: "src/core/util.ts",
        source: OWNER,
        decoy_path: "src/other/util.ts",
        decoy: OTHER,
        diff: DIFF,
    };
    classify_owner(&owner, files, body, label)
}

/// The owner module, its same-named decoy and the diff that changes the owner.
struct Owner<'a> {
    path: &'a str,
    source: &'a str,
    decoy_path: &'a str,
    decoy: &'a str,
    diff: &'a str,
}

fn classify_owner(
    owner: &Owner,
    files: &[(&str, &str)],
    body: &str,
    label: &str,
) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-ns-chain-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"devDependencies":{"vitest":"*"}}"#,
    )?;
    write_file(root, owner.path, owner.source)?;
    write_file(root, owner.decoy_path, owner.decoy)?;
    for (path, contents) in files {
        write_file(root, path, contents)?;
    }
    write_file(
        root,
        "test/util.test.ts",
        &format!(
            "import * as z from '../src/index';\nimport {{ it, expect, vi }} from 'vitest';\n\nit('plain', () => {{\n  {body}\n}});\n"
        ),
    )?;
    write_file(root, "change.diff", owner.diff)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{label}: spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{label}: ripr check exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{label}: not JSON: {error}"))?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{label}: missing findings: {report}"))?;
    assert_eq!(findings.len(), 1, "{label}: {report}");
    let finding = findings.first().ok_or("missing finding")?;
    assert_eq!(finding["probe"]["file"], owner.path, "{label}: {finding}");
    Ok(finding.clone())
}

fn assert_related(files: &[(&str, &str)], body: &str, label: &str) -> Result<(), String> {
    let finding = classify(files, body, label)?;
    assert_ne!(
        finding["classification"], "no_static_path",
        "{label}: {finding}"
    );
    assert!(
        finding["related_tests"][0]["relation_reason"].is_string(),
        "{label}: {finding}"
    );
    Ok(())
}

fn assert_unrelated(files: &[(&str, &str)], body: &str, label: &str) -> Result<(), String> {
    let finding = classify(files, body, label)?;
    assert_eq!(
        finding["classification"], "no_static_path",
        "{label}: {finding}"
    );
    Ok(())
}

const ONE_LEVEL: [(&str, &str); 1] = [("src/index.ts", "export * as util from './core/util';\n")];
const TWO_LEVELS: [(&str, &str); 2] = [
    ("src/index.ts", "export * as core from './core/index';\n"),
    ("src/core/index.ts", "export * as util from './util';\n"),
];
const IMPORT_THEN_EXPORT: [(&str, &str); 1] = [(
    "src/index.ts",
    "import * as util from './core/util';\nexport { util };\n",
)];
const DECOY_MODULE: [(&str, &str); 1] =
    [("src/index.ts", "export * as util from './other/util';\n")];
const PLAIN_OBJECT: [(&str, &str); 1] = [(
    "src/index.ts",
    "import { isPlainObject } from './other/util';\nexport const util = { isPlainObject };\n",
)];

#[test]
fn one_level_namespace_reexport_chain_relates() -> Result<(), String> {
    assert_related(
        &ONE_LEVEL,
        "expect(z.util.isPlainObject({})).toEqual(true);",
        "one level",
    )
}

#[test]
fn two_level_namespace_reexport_chain_relates() -> Result<(), String> {
    assert_related(
        &TWO_LEVELS,
        "expect(z.core.util.isPlainObject({})).toEqual(true);",
        "two levels",
    )
}

#[test]
fn import_then_export_namespace_chain_relates() -> Result<(), String> {
    assert_related(
        &IMPORT_THEN_EXPORT,
        "expect(z.util.isPlainObject({})).toEqual(true);",
        "import then export",
    )
}

#[test]
fn chain_through_a_different_module_stays_unrelated() -> Result<(), String> {
    assert_unrelated(
        &DECOY_MODULE,
        "expect(z.util.isPlainObject({})).toEqual(true);",
        "same-named function in another module",
    )?;
    assert_unrelated(
        &TWO_LEVELS,
        "expect(z.util.isPlainObject({})).toEqual(true);",
        "link missing from the chain",
    )?;
    assert_unrelated(
        &PLAIN_OBJECT,
        "expect(z.util.isPlainObject({})).toEqual(true);",
        "link is an object value, not a namespace re-export",
    )
}

#[test]
fn rebound_replaced_or_unreal_chain_calls_stay_unrelated() -> Result<(), String> {
    let cases = [
        (
            "local shadow",
            "const z = { util: { isPlainObject: () => true } };\n  expect(z.util.isPlainObject({})).toEqual(true);",
        ),
        (
            "spy on the chain",
            "vi.spyOn(z.util, 'isPlainObject').mockReturnValue(true);\n  expect(z.util.isPlainObject({})).toEqual(true);",
        ),
        (
            "assignment through the chain",
            "z.util.isPlainObject = () => true;\n  expect(z.util.isPlainObject({})).toEqual(true);",
        ),
        (
            "optional link",
            "expect(z.util?.isPlainObject({})).toEqual(true);",
        ),
        (
            "alias of the sub-namespace",
            "const u = z.util;\n  expect(u.isPlainObject({})).toEqual(true);",
        ),
        (
            "comment only",
            "// z.util.isPlainObject({})\n  expect(1).toEqual(1);",
        ),
        (
            "string only",
            "const s = 'z.util.isPlainObject(';\n  expect(s.length).toEqual(22);",
        ),
    ];
    for (label, body) in cases {
        assert_unrelated(&ONE_LEVEL, body, label)?;
    }
    Ok(())
}

const CART: &str = "export class Cart {\n  total(): number {\n    return 1 + 1;\n  }\n}\n";
const DECOY_CART: &str = "export class Cart {\n  total(): number {\n    return 9;\n  }\n}\n";
const CART_DIFF: &str = "diff --git a/src/core/cart.ts b/src/core/cart.ts\n--- a/src/core/cart.ts\n+++ b/src/core/cart.ts\n@@ -1,5 +1,5 @@\n export class Cart {\n   total(): number {\n-    return 1 + 1;\n+    return 1 + 2;\n   }\n }\n";

fn cart(files: &[(&str, &str)], body: &str, label: &str) -> Result<Value, String> {
    let owner = Owner {
        path: "src/core/cart.ts",
        source: CART,
        decoy_path: "src/other/cart.ts",
        decoy: DECOY_CART,
        diff: CART_DIFF,
    };
    classify_owner(&owner, files, body, label)
}

/// #18086 review: a class reached through the chain (`new z.util.Cart()`) is
/// the owner's own constructed instance, so the direct owner call earns
/// `exposed`; only function calls through the chain stay `weakly_exposed`.
/// The same-named decoy class in another module stays unrelated.
#[test]
fn class_constructed_through_a_namespace_chain_is_exposed_and_a_decoy_is_not() -> Result<(), String>
{
    let body = "expect(new z.util.Cart().total()).toEqual(2);";
    let finding = cart(
        &[("src/index.ts", "export * as util from './core/cart';\n")],
        body,
        "class through chain",
    )?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    assert_eq!(
        finding["related_tests"][0]["relation_reason"], "direct_owner_call",
        "{finding}"
    );
    let finding = cart(
        &[("src/index.ts", "export * as util from './other/cart';\n")],
        body,
        "decoy class",
    )?;
    assert_eq!(finding["classification"], "no_static_path", "{finding}");
    Ok(())
}

/// A same-named export from `export * from './b'` collides with the namespace
/// link, so the chain is not followed to the owner, in either order.
#[test]
fn namespace_link_colliding_with_a_star_export_stays_weak() -> Result<(), String> {
    let b = (
        "src/b.ts",
        "export const util = { isPlainObject: (o: unknown) => true };\n",
    );
    for index in [
        "export * as util from './core/util';\nexport * from './b';\n",
        "export * from './b';\nexport * as util from './core/util';\n",
    ] {
        let finding = classify(
            &[("src/index.ts", index), b],
            "expect(z.util.isPlainObject({})).toEqual(true);",
            "collision",
        )?;
        assert_eq!(
            finding["classification"], "weakly_exposed",
            "{index}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn non_null_assertion_link_stays_unrelated() -> Result<(), String> {
    assert_unrelated(
        &ONE_LEVEL,
        "expect(z.util!.isPlainObject({})).toEqual(true);",
        "non-null assertion on the link",
    )
}
