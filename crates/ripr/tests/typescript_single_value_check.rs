//! `t.true(x)`, `assert.isTrue(x)` and `toBeNull()` accept one value only, as
//! `toBe(true)` and `toBe(null)` do (#21212).
//!
//! ripr read them as a truthiness check and asked for an exact assertion the
//! test already has. Checks that accept any truthy value keep that advice.
//! Every case runs `ripr check`, the production path.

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

/// The class of the finding on the statement `new` of `seen`, which was `old`
/// before, beside a test that runs `check` under `imports`.
fn class_after(old: &str, new: &str, imports: &str, check: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-single-value-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "src/seen.ts",
        &format!("export function seen(value: any) {{\n  {new}\n}}\n"),
    )?;
    write_file(
        root,
        "test/seen.test.ts",
        &format!(
            "{imports}\nimport {{ seen }} from '../src/seen';\n\ntest('sees it', (t: any) => {{\n  {check}\n}});\n"
        ),
    )?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/seen.ts b/src/seen.ts\n--- a/src/seen.ts\n+++ b/src/seen.ts\n@@ -1,3 +1,3 @@\n export function seen(value: any) {{\n-  {old}\n+  {new}\n }}\n"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("parse ripr check JSON: {error}"))?;
    report["findings"]
        .as_array()
        .and_then(|findings| {
            findings
                .iter()
                .find(|finding| finding["probe"]["line"].as_u64() == Some(2))
        })
        .and_then(|finding| {
            let class = finding["classification"].as_str()?;
            Some(class.to_string())
        })
        .ok_or_else(|| format!("no finding for `{check}`: {report}"))
}

const AVA: &str = "import test from 'ava';";
const TAPE: &str = "import test from 'tape';";
const CHAI: &str = "import { assert, expect } from 'chai';\nimport { test } from 'mocha';";
const VITEST: &str = "import { expect, test } from 'vitest';";

fn assert_rows(rows: &[(&str, &str, &str)], is_exact: bool) -> Result<(), String> {
    let mut wrong = Vec::new();
    for (value, imports, check) in rows {
        // As truthy or as falsy as the new value: only a check for the new
        // value itself fails on the old line.
        let old = match *value {
            "true" => "1",
            "undefined" => "null",
            _ => "0",
        };
        let class = class_after(
            &format!("return {old};"),
            &format!("return {value};"),
            imports,
            check,
        )?;
        if (class == "exposed") != is_exact {
            wrong.push(format!("`{check}` under `{imports}` reads {class}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

#[test]
fn a_check_that_accepts_one_value_is_exact() -> Result<(), String> {
    assert_rows(
        &[
            ("true", VITEST, "expect(seen(1)).toBe(true);"),
            ("true", AVA, "t.true(seen(1));"),
            ("true", AVA, "t.true(seen(1), 'is seen');"),
            ("true", AVA, "t.true(seen(['a', { b: 1 > 0 }]));"),
            ("false", AVA, "t.false(seen(1));"),
            ("true", CHAI, "assert.isTrue(seen(1));"),
            ("false", CHAI, "assert.isFalse(seen(1), 'not seen');"),
            ("true", CHAI, "expect(seen(1)).to.be.true;"),
            ("false", CHAI, "expect(seen(1)).to.be.false;"),
            ("true", VITEST, "expect(seen(1)).to.be.true;"),
            ("null", VITEST, "expect(seen(1)).toBe(null);"),
            ("null", VITEST, "expect(seen(1)).toBeNull();"),
            ("null", CHAI, "assert.isNull(seen(1));"),
            ("null", CHAI, "expect(seen(1)).to.be.null;"),
            ("undefined", VITEST, "expect(seen(1)).toBeUndefined();"),
            ("undefined", CHAI, "assert.isUndefined(seen(1), 'none');"),
            ("undefined", CHAI, "expect(seen(1)).to.be.undefined;"),
        ],
        true,
    )
}

/// Each of these passes on the old line too.
#[test]
fn a_check_that_accepts_more_stays_loose() -> Result<(), String> {
    assert_rows(
        &[
            ("true", AVA, "t.truthy(seen(1));"),
            ("false", AVA, "t.falsy(seen(1));"),
            ("true", TAPE, "t.true(seen(1));"),
            ("false", TAPE, "t.false(seen(1));"),
            ("true", AVA, "t.true(Boolean(seen(1)));"),
            ("true", AVA, "t.true(Number.isInteger(Number(seen(1))));"),
            ("true", AVA, "t.true(seen(1) ? true : false);"),
            ("true", AVA, "t.true(seen(1) > 0);"),
            ("false", AVA, "t.true(!seen(1));"),
            ("true", AVA, "t.true(seen(1) !== 0);"),
            ("true", AVA, "t.true(seen(1) && true);"),
            ("false", AVA, "t.false(seen(1) || false);"),
            ("true", CHAI, "assert.isFalse(seen(1) === 2);"),
            ("true", CHAI, "assert.isOk(seen(1));"),
            ("true", CHAI, "assert.isTrue(!!seen(1));"),
            ("true", CHAI, "expect(seen(1)).to.be.ok;"),
            ("true", CHAI, "expect(seen(1)).to.not.be.false;"),
            ("false", CHAI, "expect(seen(1)).to.not.be.true;"),
        ],
        false,
    )
}

/// `true` stays the answer for this input when the changed line breaks.
#[test]
fn a_check_for_one_value_says_little_about_other_lines() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (old, new, imports, check) in [
        (
            "return value >= 9 && value < 17;",
            "return 9 <= value && value < 17;",
            CHAI,
            "expect(seen(12)).to.be.true;",
        ),
        (
            "return value > 9;",
            "return value > 10;",
            AVA,
            "t.true(seen(12));",
        ),
        (
            "value = value.next ?? null; return value === null;",
            "value = value.next; return value === null;",
            AVA,
            "t.true(seen({ next: null }));",
        ),
    ] {
        let class = class_after(old, new, imports, check)?;
        if class != "weakly_exposed" {
            wrong.push(format!("`{new}` beside `{check}` reads {class}"));
        }
    }
    let boundary = class_after(
        "return value > 10;",
        "return value > 9;",
        AVA,
        "t.true(seen(10));",
    )?;
    if boundary != "exposed" {
        wrong.push(format!("the input between the bounds reads {boundary}"));
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}
