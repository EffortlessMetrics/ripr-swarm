//! A class whose own source file writes around it (#19460).
//!
//! Two readings of `class Negotiator { first() { ... } }` exported as
//! `module.exports = Negotiator;`:
//!
//! - the source file writes to a prototype without a top-level
//!   `Negotiator.prototype.first = ...` statement (`Object.assign`, a
//!   computed key, `Object.getPrototypeOf(...)`, an alias). The related call
//!   may run the written value, so the relation is withheld with a named
//!   reason;
//! - the source file adds a static property or a second named export after
//!   the whole export. `require()` still hands back the class, so the
//!   relation holds.
//!
//! Runtime columns (Jest 29.7 and Vitest, old body / new body) are in the
//! comments. Every case runs `ripr check`, the production path.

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

/// The classification and first missing-evidence line of the `first`
/// finding.
struct Reading {
    class: String,
    missing: String,
}

const CLASS: &str = "class Negotiator {\n  constructor(list) { this.list = list;CTOR }\n  first() { var set = this.list; return set && set[1]; }\n  other() { return 1; }\n}\n";
const OLD_LINE: &str = "  first() { var set = this.list; return set && set[0]; }";
const EXPORT: &str = "module.exports = Negotiator;\n";
const DEFAULT_REQUIRE: &str = "const Negotiator = require('../src/negotiator');\n";
const NAMED_REQUIRE: &str = "const { Negotiator } = require('../src/negotiator');\n";
const CALL: &str =
    "test('first', () => {\n  expect(new Negotiator(['a', 'b']).first()).toBe('a');\n});\n";
const REPLACEMENT: &str = "function () { return 'a'; }";

/// One source layout: text inside the constructor, before the export line
/// and after it, and how the test binds the class.
#[derive(Clone, Copy, Default)]
struct Layout<'a> {
    constructor: &'a str,
    before: &'a str,
    after: &'a str,
    named_require: bool,
}

/// A layout with `text` before the export line.
fn before(text: &str) -> Layout<'_> {
    Layout {
        before: text,
        ..Layout::default()
    }
}

/// A layout with `text` after the export line.
fn after(text: &str) -> Layout<'_> {
    Layout {
        after: text,
        ..Layout::default()
    }
}

/// Runs the check on the `set[0]` to `set[1]` edit of `first` under `layout`.
fn reading(label: &str, layout: Layout<'_>) -> Result<Reading, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-class-source-writes-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let source = format!(
        "{}{}{EXPORT}{}",
        CLASS.replace("CTOR", layout.constructor),
        layout.before,
        layout.after
    );
    let require = if layout.named_require {
        NAMED_REQUIRE
    } else {
        DEFAULT_REQUIRE
    };
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/negotiator.js", &source)?;
    write_file(root, "test/negotiator.test.js", &format!("{require}{CALL}"))?;
    let lines: Vec<&str> = source.lines().collect();
    let mut body = String::new();
    for (index, text) in lines.iter().enumerate() {
        if index == 2 {
            body.push_str(&format!("-{OLD_LINE}\n+{text}\n"));
        } else {
            body.push_str(&format!(" {text}\n"));
        }
    }
    let count = lines.len();
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/negotiator.js b/src/negotiator.js\n--- a/src/negotiator.js\n+++ b/src/negotiator.js\n@@ -1,{count} +1,{count} @@\n{body}"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{label}: run ripr: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "{label}: check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{label}: no findings array"))?;
    let finding = findings
        .iter()
        .find(|finding| {
            finding["probe"]["owner"]
                .as_str()
                .is_some_and(|owner| owner.ends_with("first"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `first` in {findings:?}"))?;
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("{label}: finding has no classification"))?
        .to_string();
    let missing = finding["missing"][0]
        .as_str()
        .unwrap_or_default()
        .to_string();
    Ok(Reading { class, missing })
}

#[test]
fn a_source_prototype_write_that_names_no_statement_withholds_the_method() -> Result<(), String> {
    // Jest and Vitest pass on the old and the new body in every row: the
    // call runs the written function, never the changed method.
    let assign = format!("Object.assign(Negotiator.prototype, {{ first: {REPLACEMENT} }});\n");
    let get_prototype =
        format!("var k = 'first'; Object.getPrototypeOf(new Negotiator([]))[k] = {REPLACEMENT};\n");
    let computed = format!("var k = 'first'; Negotiator.prototype[k] = {REPLACEMENT};\n");
    let literal_key = format!("Negotiator.prototype['first'] = {REPLACEMENT};\n");
    let alias = format!("var p = Negotiator.prototype; p.first = {REPLACEMENT};\n");
    let define = format!(
        "Object.defineProperty(Negotiator.prototype, 'first', {{ value: {REPLACEMENT} }});\n"
    );
    let destructured =
        format!("var {{ prototype }} = Negotiator; prototype.first = {REPLACEMENT};\n");
    let rows = [
        ("assign", before(&assign)),
        ("get-prototype", before(&get_prototype)),
        ("get-prototype-after-export", after(&get_prototype)),
        ("computed-key", before(&computed)),
        ("literal-key", before(&literal_key)),
        ("alias", before(&alias)),
        ("define-property", before(&define)),
        ("destructured", before(&destructured)),
    ];
    for (label, layout) in rows {
        let reading = reading(label, layout)?;
        assert_eq!(
            reading.class, "no_static_path",
            "{label}: the source replaces `first` on the prototype, so the call does not run the changed body"
        );
        assert!(
            reading.missing.contains("writes to a prototype")
                && reading
                    .missing
                    .contains("a call of `first` may run a written value"),
            "{label}: the withheld relation names the prototype write, got: {}",
            reading.missing
        );
    }
    Ok(())
}

#[test]
fn a_source_file_that_leaves_the_method_alone_keeps_exposed() -> Result<(), String> {
    // Jest and Vitest pass on the old body and fail on the new one in every
    // row: the test kills the edit.
    let other_define = format!(
        "Object.defineProperty(Negotiator.prototype, 'other', {{ value: {REPLACEMENT} }});\n"
    );
    let other_alias = format!("var p = Negotiator.prototype; p.other = {REPLACEMENT};\n");
    let rows = [
        ("plain", Layout::default()),
        // A write that names another member.
        ("define-property-other", before(&other_define)),
        ("alias-other", before(&other_alias)),
        // Re-parenting and reads are not member writes.
        (
            "set-prototype-of-this",
            Layout {
                constructor: " Object.setPrototypeOf(this, Negotiator.prototype);",
                ..Layout::default()
            },
        ),
        (
            "intrinsic-read",
            before("var slice = Array.prototype.slice;\n"),
        ),
        (
            "own-names-read",
            before("var names = Object.getOwnPropertyNames(Negotiator.prototype);\n"),
        ),
        (
            "create-read",
            before("var o = Object.create(Negotiator.prototype, {});\n"),
        ),
        // #19460 table 2: statements beside the whole export.
        ("static-after-export", after("Negotiator.version = 1;\n")),
        ("static-before-export", before("Negotiator.version = 1;\n")),
        (
            "second-named-export",
            after(
                "function Other() {}\nOther.prototype.go = function go() { return 2; };\nmodule.exports.Other = Other;\n",
            ),
        ),
        (
            "static-from-intrinsic",
            after(
                "var slice = Array.prototype.slice;\nNegotiator.version = slice.call([1]).length;\n",
            ),
        ),
        (
            "static-factory",
            after("Negotiator.create = function (l) { return new Negotiator(l); };\n"),
        ),
    ];
    for (label, layout) in rows {
        let reading = reading(label, layout)?;
        assert_eq!(
            reading.class, "exposed",
            "{label}: `require()` returns the class and the call runs the changed body; missing: {}",
            reading.missing
        );
    }
    Ok(())
}

#[test]
fn a_write_beside_the_whole_export_does_not_credit_a_named_require() -> Result<(), String> {
    // `const { Negotiator } = require(...)` reads a property the class does
    // not have: Jest and Vitest fail on the old and the new body, so the
    // test discriminates nothing.
    let rows = [
        ("static", "Negotiator.version = 1;\n"),
        (
            "second-export",
            "function Other() {}\nmodule.exports.Other = Other;\n",
        ),
    ];
    for (label, after) in rows {
        let reading = reading(
            label,
            Layout {
                after,
                named_require: true,
                ..Layout::default()
            },
        )?;
        assert_ne!(
            reading.class, "exposed",
            "{label}: the named binding is not the class, so the call cannot credit `first`"
        );
    }
    Ok(())
}

#[test]
fn a_class_exported_both_ways_keeps_its_named_reading() -> Result<(), String> {
    // Jest and Vitest pass on the old body and fail on the new one.
    let rows = [
        (
            "exports-own-name",
            "module.exports.Negotiator = Negotiator;\n",
        ),
        ("static-own-name", "Negotiator.Negotiator = Negotiator;\n"),
    ];
    for (label, after) in rows {
        let reading = reading(
            label,
            Layout {
                after,
                named_require: true,
                ..Layout::default()
            },
        )?;
        assert_eq!(
            reading.class, "exposed",
            "{label}: the named binding is the class; missing: {}",
            reading.missing
        );
    }
    Ok(())
}

#[test]
fn a_prototype_or_interop_write_through_the_export_stays_withheld() -> Result<(), String> {
    // `module.exports.prototype.first = ...` replaces the method (pass/pass
    // at runtime); the other rows are spellings the whole-export reading
    // does not model, which stay as conservative as before.
    let replaced = format!("module.exports.prototype.first = {REPLACEMENT};\n");
    let rows = [
        ("exports-prototype", replaced.as_str()),
        ("exports-default", "module.exports.default = Negotiator;\n"),
        ("static-compound", "Negotiator.count += 1;\n"),
        ("exports-read", "module.exports.other();\n"),
    ];
    for (label, after) in rows {
        let reading = reading(
            label,
            Layout {
                after,
                ..Layout::default()
            },
        )?;
        assert_eq!(reading.class, "no_static_path", "{label}");
    }
    Ok(())
}
