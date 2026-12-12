//! A class method replaced outside the test body (#18227).
//!
//! `Negotiator.prototype.first = ...` written in a hook or at the top level,
//! through a prototype alias, `Object.defineProperty`, `Object.assign` or
//! `Reflect.set`, makes the related call run the replacement, so the changed
//! method body never executes. The relation is withheld (`no_static_path`);
//! a control without a prototype write keeps `exposed`. Every case runs
//! `ripr check`, the production path.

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

/// The classification of one finding.
struct OwnerFinding {
    class: String,
}

/// Writes `files` plus a diff that changes line `line` of `owner_file` from
/// `old` to its current text, runs the check, and returns the finding whose
/// owner ends with `owner_name`.
fn owner_finding(
    label: &str,
    files: &[(&str, &str)],
    owner_file: &str,
    (line, old): (usize, &str),
    owner_name: &str,
) -> Result<OwnerFinding, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-proto-replace-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    let mut owner_source = None;
    for (path, contents) in files {
        write_file(root, path, contents)?;
        if *path == owner_file {
            owner_source = Some(*contents);
        }
    }
    let owner_source = owner_source.ok_or_else(|| format!("{label}: no owner file"))?;
    let lines: Vec<&str> = owner_source.lines().collect();
    let new = lines
        .get(line - 1)
        .ok_or_else(|| format!("{label}: owner file has no line {line}"))?;
    let mut body = String::new();
    for (index, text) in lines.iter().enumerate() {
        if index + 1 == line {
            body.push_str(&format!("-{old}\n+{new}\n"));
        } else {
            body.push_str(&format!(" {text}\n"));
        }
    }
    let count = lines.len();
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{owner_file} b/{owner_file}\n--- a/{owner_file}\n+++ b/{owner_file}\n@@ -1,{count} +1,{count} @@\n{body}"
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
                .is_some_and(|owner| owner.ends_with(owner_name))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `{owner_name}` in {findings:?}"))?;
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("{label}: finding has no classification"))?
        .to_string();
    Ok(OwnerFinding { class })
}

const OWNER: &str = "class Negotiator {\n  constructor(list) { this.list = list; }\n  first() { var set = this.list; return set && set[1]; }\n  other() { return 1; }\n}\nmodule.exports = Negotiator;\n";
const OLD_LINE: &str = "  first() { var set = this.list; return set && set[0]; }";
const CALL: &str =
    "test('first', () => {\n  assert.strictEqual(new Negotiator(['a', 'b']).first(), 'a');\n});\n";

fn class_of(label: &str, prelude: &str) -> Result<String, String> {
    let test = format!(
        "const test = require('node:test');\nconst assert = require('node:assert');\nconst Negotiator = require('../src/negotiator');\n{prelude}\n{CALL}"
    );
    let found = owner_finding(
        label,
        &[
            ("package.json", "{\"name\":\"p\",\"version\":\"1.0.0\"}\n"),
            ("src/negotiator.js", OWNER),
            ("test/n.test.js", &test),
        ],
        "src/negotiator.js",
        (3, OLD_LINE),
        "first",
    )?;
    Ok(found.class)
}

#[test]
fn a_prototype_write_outside_the_test_body_withholds_the_relation() -> Result<(), String> {
    for (label, prelude) in [
        (
            "top",
            "Negotiator.prototype.first = function () { return 'a'; };",
        ),
        (
            "hook",
            "const { beforeEach } = require('node:test');\nbeforeEach(() => { Negotiator.prototype.first = () => 'a'; });",
        ),
        (
            "alias",
            "const proto = Negotiator.prototype; proto.first = () => 'a';",
        ),
        (
            "define",
            "Object.defineProperty(Negotiator.prototype, 'first', { value: () => 'a' });",
        ),
        (
            "define-alias",
            "const p = Negotiator.prototype;\nObject.defineProperty(p,\n  'first', { value: () => 'a' });",
        ),
        (
            "assign",
            "Object.assign(Negotiator.prototype, { first: () => 'a' });",
        ),
        (
            "reflect",
            "Reflect.set(Negotiator.prototype, 'first', () => 'a');",
        ),
        (
            "bracket",
            "const p = Negotiator.prototype; p['first'] = () => 'a';",
        ),
        (
            "computed",
            "const p = Negotiator.prototype; const k = 'first'; p[k] = () => 'a';",
        ),
        (
            "replace-property",
            "jest.replaceProperty(Negotiator.prototype, 'first', () => 'a');",
        ),
        (
            "spy-alias",
            "const spy = sinon.stub; spy(Negotiator.prototype, 'first');",
        ),
        (
            "sinon-var-key",
            "const m = 'first'; sinon.stub(Negotiator.prototype, m).returns('a');",
        ),
        (
            "ctor-write",
            "Negotiator.prototype.constructor = class Sub {};",
        ),
        (
            "set-proto-instance",
            "const i = new Negotiator(['a', 'b']); Object.setPrototypeOf(i, { first() { return 'a'; } });",
        ),
        (
            "proto-assign-instance",
            "const i = new Negotiator(['a', 'b']); i.__proto__ = { first() { return 'a'; } };",
        ),
        (
            // #18322: a read-only name bound to a mutator is the mutator.
            "aliased-object-assign",
            "const create = Object.assign; create(Negotiator.prototype, { first() { return 'a'; } });",
        ),
    ] {
        let class = class_of(label, prelude)?;
        if class == "exposed" || class != "no_static_path" {
            return Err(format!("{label}: expected no_static_path, got {class}"));
        }
    }
    Ok(())
}

#[test]
fn controls_without_a_prototype_write_keep_exposed() -> Result<(), String> {
    for (label, prelude) in [
        ("plain", ""),
        (
            "array-prototype-read",
            "const s = Array.prototype.slice.call([1]);",
        ),
        (
            "unrelated-shapes",
            "const s = Array.prototype.slice.call([1]);\nconst [a, b] = [1, 2];\nconst o = Object.assign({}, { x: 1 });\nconst xs = [];\nxs[0] = 1;\nObject.prototype.hasOwnProperty.call(o, 'x'); // prototype",
        ),
        (
            // #18322 opposite control: the genuine intrinsic only reads the
            // prototype it derives from.
            "genuine-object-create",
            "const derived = Object.create(Negotiator.prototype, { extra: { value: 1 } });",
        ),
        // #18840 review: spying on or stubbing a different, literally named
        // method replaces only that method; `first` keeps its credit.
        (
            "jest-spy-other",
            "const { jest } = require('@jest/globals');\njest.spyOn(Negotiator.prototype, 'other');",
        ),
        (
            "vi-spy-other",
            "const { vi } = require('vitest');\nvi.spyOn(Negotiator.prototype, 'other').mockReturnValue(2);",
        ),
        (
            "sinon-stub-other",
            "const sinon = require('sinon');\nsinon.stub(Negotiator.prototype, 'other').returns(2);",
        ),
        (
            "borrowed-has-own",
            "assert.ok(Object.prototype.hasOwnProperty.call(Negotiator.prototype, 'first'));",
        ),
    ] {
        let class = class_of(label, prelude)?;
        if class != "exposed" {
            return Err(format!("{label}: expected exposed, got {class}"));
        }
    }
    Ok(())
}
