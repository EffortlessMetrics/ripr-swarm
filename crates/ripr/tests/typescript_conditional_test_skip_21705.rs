//! #21705: conditional runtime and option skips must stay related without
//! reading `no_static_path` or a false partial-extraction gap.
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

const OWNER: &str =
    "'use strict';\nfunction f(a) {\n  return a || 400;\n}\nmodule.exports = { f };\n";
const DIFF: &str = "diff --git a/lib/v.js b/lib/v.js\nindex 1111111..2222222 100644\n--- a/lib/v.js\n+++ b/lib/v.js\n@@ -2,3 +2,3 @@\n function f(a) {\n-  return a || 400;\n+  return a || 422;\n }\n";

fn check(test_body: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-conditional-skip-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let scratch = Scratch(root);
    let root = &scratch.0;
    std::fs::create_dir_all(root.join("lib")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("test")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("lib/v.js"), OWNER).map_err(|error| error.to_string())?;
    std::fs::write(root.join("test/v.test.js"), test_body).map_err(|error| error.to_string())?;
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
    )
    .map_err(|error| error.to_string())?;
    serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())
}

fn f_finding(json: &Value) -> Result<&Value, String> {
    json["findings"]
        .as_array()
        .ok_or_else(|| "missing findings".to_string())?
        .iter()
        .find(|finding| {
            finding["probe"]["owner"]
                .as_str()
                .is_some_and(|owner| owner.contains("::f"))
        })
        .ok_or_else(|| format!("missing f finding: {json}"))
}

#[test]
fn control_without_skip_reads_exposed() -> Result<(), String> {
    let source = r#"const { test } = require('node:test');
const { f } = require('../lib/v');
test('default status', t => {
  t.assert.strictEqual(f(), 400);
});
"#;
    let json = check(source)?;
    let finding = f_finding(&json)?;
    assert_eq!(
        finding["classification"].as_str(),
        Some("exposed"),
        "{finding}"
    );
    Ok(())
}

#[test]
fn conditional_tskip_stays_related() -> Result<(), String> {
    let source = r#"const { test } = require('node:test');
const { f } = require('../lib/v');
test('default status', t => {
  if (process.platform === 'win32') {
    t.skip('windows');
    return;
  }
  t.assert.strictEqual(f(), 400);
});
"#;
    let json = check(source)?;
    let finding = f_finding(&json)?;
    assert_ne!(
        finding["classification"].as_str(),
        Some("no_static_path"),
        "{finding}"
    );
    assert_ne!(
        finding["classification"].as_str(),
        Some("exposed"),
        "conditional body skip must not credit a strong oracle: {finding}"
    );
    assert!(
        !finding["related_tests"]
            .as_array()
            .is_some_and(|tests| tests.is_empty()),
        "{finding}"
    );
    Ok(())
}

#[test]
fn conditional_option_skip_stays_related() -> Result<(), String> {
    let source = r#"const { test } = require('node:test');
const { f } = require('../lib/v');
test('default status', { skip: process.platform === 'win32' }, t => {
  t.assert.strictEqual(f(), 400);
});
"#;
    let json = check(source)?;
    let finding = f_finding(&json)?;
    assert_ne!(
        finding["classification"].as_str(),
        Some("no_static_path"),
        "{finding}"
    );
    assert!(
        !finding["related_tests"]
            .as_array()
            .is_some_and(|tests| tests.is_empty()),
        "{finding}"
    );
    Ok(())
}

#[test]
fn unconditional_option_and_modifier_skips_stay_conservative() -> Result<(), String> {
    for source in [
        r#"const { test } = require('node:test');
const { f } = require('../lib/v');
test('skipped', { skip: true }, t => { t.assert.strictEqual(f(), 400); });
"#,
        r#"const { test } = require('node:test');
const { f } = require('../lib/v');
test('skipped', { skip: 'windows' }, t => { t.assert.strictEqual(f(), 400); });
"#,
        r#"const { test } = require('node:test');
const { f } = require('../lib/v');
test.skip('skipped', t => { t.assert.strictEqual(f(), 400); });
"#,
        r#"const { test } = require('node:test');
const { f } = require('../lib/v');
test('skipped', t => { t.skip(); t.assert.strictEqual(f(), 400); });
"#,
    ] {
        let json = check(source)?;
        let finding = f_finding(&json)?;
        assert_ne!(
            finding["classification"].as_str(),
            Some("exposed"),
            "{source}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn identifier_skip_option_stays_related() -> Result<(), String> {
    let source = r#"const { test } = require('node:test');
const { f } = require('../lib/v');
const isWin = process.platform === 'win32';
test('default status', { skip: isWin }, t => {
  t.assert.strictEqual(f(), 400);
});
"#;
    let json = check(source)?;
    let finding = f_finding(&json)?;
    assert_ne!(
        finding["classification"].as_str(),
        Some("no_static_path"),
        "{finding}"
    );
    assert!(
        !finding["related_tests"]
            .as_array()
            .is_some_and(|tests| tests.is_empty()),
        "{finding}"
    );
    Ok(())
}

#[test]
fn shorthand_skip_option_stays_related() -> Result<(), String> {
    let source = r#"const { test } = require('node:test');
const { f } = require('../lib/v');
const skip = process.platform === 'win32';
test('default status', { skip }, t => {
  t.assert.strictEqual(f(), 400);
});
"#;
    let json = check(source)?;
    let finding = f_finding(&json)?;
    assert_ne!(
        finding["classification"].as_str(),
        Some("no_static_path"),
        "{finding}"
    );
    assert!(
        !finding["related_tests"]
            .as_array()
            .is_some_and(|tests| tests.is_empty()),
        "{finding}"
    );
    Ok(())
}

#[test]
fn skip_false_option_stays_exposed() -> Result<(), String> {
    let source = r#"const { test } = require('node:test');
const { f } = require('../lib/v');
test('runs', { skip: false }, t => { t.assert.strictEqual(f(), 400); });
"#;
    let json = check(source)?;
    let finding = f_finding(&json)?;
    assert_eq!(
        finding["classification"].as_str(),
        Some("exposed"),
        "{finding}"
    );
    Ok(())
}

#[test]
fn vitest_shape_conditional_ctx_skip_stays_related() -> Result<(), String> {
    let source = r#"import { test, expect } from 'vitest';
import { f } from '../lib/v.js';
test('default status', t => {
  if (process.platform === 'win32') t.skip();
  expect(f()).toBe(400);
});
"#;
    let json = check(source)?;
    let finding = f_finding(&json)?;
    assert_ne!(
        finding["classification"].as_str(),
        Some("no_static_path"),
        "{finding}"
    );
    assert!(
        !finding["related_tests"]
            .as_array()
            .is_some_and(|tests| tests.is_empty()),
        "{finding}"
    );
    Ok(())
}
