//! #20187: `t.test(title, fn)` and `t.it(title, fn)`, with `t` bound to
//! `require('node:test')` or its default import, register a test like
//! `t(title, fn)`. They were not indexed, so a function they test read
//! `no_static_path`. They now read like the bare spelling, and `.skip`,
//! `.todo`, a rebound root and a root from another module stay unindexed.

#![cfg(feature = "lang-typescript")]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, Mode, OutputFormat, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const OWNER: &str = "export function f(x: number) {\n  return x + 2;\n}\n";
const DIFF: &str = "diff --git a/src/f.ts b/src/f.ts\n--- a/src/f.ts\n+++ b/src/f.ts\n@@ -1,3 +1,3 @@\n export function f(x: number) {\n-  return x + 1;\n+  return x + 2;\n }\n";

/// The class of the one finding on `f` for a test file holding `test_file`.
fn f_class(test_file: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-node-test-member-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let scratch = Scratch(root);
    let root = &scratch.0;
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = ['typescript']\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/f.ts"), OWNER).map_err(|error| error.to_string())?;
    std::fs::write(root.join("tests/f.test.ts"), test_file).map_err(|error| error.to_string())?;
    let diff_file = root.join("change.diff");
    std::fs::write(&diff_file, DIFF).map_err(|error| error.to_string())?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript];
    let report = check_workspace_with_config(
        CheckInput {
            root: root.clone(),
            diff_file: Some(diff_file),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let classes: Vec<String> = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter_map(|finding| finding["classification"].as_str().map(str::to_string))
        .collect();
    match classes.as_slice() {
        [class] => Ok(class.clone()),
        other => Err(format!("premise: one finding on f, got {other:?}: {json}")),
    }
}

fn node(header: &str, registration: &str) -> String {
    format!(
        "{header}\nconst assert = require('node:assert');\nconst {{ f }} = require('../src/f');\n\n{registration}('a', () => {{\n  assert.strictEqual(f(1), 3);\n}});\n"
    )
}

#[test]
fn a_node_test_member_registration_reads_like_the_bare_spelling() -> Result<(), String> {
    let bare = f_class(&node("const test = require('node:test');", "test"))?;
    if bare != "exposed" {
        return Err(format!(
            "premise: the bare node:test test reads exposed, got {bare}"
        ));
    }
    for (header, registration) in [
        ("const t = require('node:test');", "t.test"),
        ("const t = require('node:test');", "t.it"),
        ("import t from 'node:test';", "t.test"),
        ("import t from 'node:test';", "t.it"),
    ] {
        assert_eq!(
            f_class(&node(header, registration))?,
            bare,
            "{header} {registration}"
        );
    }
    Ok(())
}

#[test]
fn other_member_spellings_and_roots_stay_unindexed() -> Result<(), String> {
    for (header, registration) in [
        ("const t = require('node:test');", "t.test.skip"),
        ("const t = require('node:test');", "t.test.todo"),
        ("const t = require('node:test');", "t.skip"),
        ("const t = require('node:test');", "t.describe"),
        (
            "let t = require('node:test');\nt = { test() {} };",
            "t.test",
        ),
        ("const t = require('./helper');", "t.test"),
        ("import { test } from 'node:test';", "test.test"),
        ("import * as v from 'vitest';", "v.test"),
    ] {
        assert_eq!(
            f_class(&node(header, registration))?,
            "no_static_path",
            "{header} {registration}"
        );
    }
    Ok(())
}
