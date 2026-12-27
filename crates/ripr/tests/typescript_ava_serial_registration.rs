//! #20187: AVA's `test.serial(title, fn)` registers a test like
//! `test(title, fn)`. It was not indexed, so a function it tests read
//! `no_static_path`. It now reads like the bare spelling, and
//! `test.serial.skip` and a `serial` member of a non-AVA root stay
//! unindexed.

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
        "ripr-ts-ava-serial-{}-{}",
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

fn ava(registration: &str) -> String {
    format!(
        "import test from 'ava';\nimport {{ f }} from '../src/f';\n\n{registration}('a', (t) => {{\n  t.is(f(1), 3);\n}});\n"
    )
}

#[test]
fn an_ava_serial_test_reads_like_the_bare_registration() -> Result<(), String> {
    let bare = f_class(&ava("test"))?;
    if bare != "exposed" {
        return Err(format!(
            "premise: the bare AVA test reads exposed, got {bare}"
        ));
    }
    let serial = f_class(&ava("test.serial"))?;
    if serial != bare {
        return Err(format!(
            "test.serial registers the same test as test: {serial} vs {bare}"
        ));
    }
    Ok(())
}

#[test]
fn a_skipped_serial_test_or_a_non_ava_serial_member_stays_unindexed() -> Result<(), String> {
    let skipped = f_class(&ava("test.serial.skip"))?;
    if skipped == "exposed" || skipped == "weakly_exposed" {
        return Err(format!("test.serial.skip never runs; got {skipped}"));
    }
    let vitest = f_class(
        "import { test, expect } from 'vitest';\nimport { f } from '../src/f';\n\ntest.serial('a', () => {\n  expect(f(1)).toBe(3);\n});\n",
    )?;
    if vitest == "exposed" || vitest == "weakly_exposed" {
        return Err(format!("Vitest has no test.serial; got {vitest}"));
    }
    Ok(())
}
