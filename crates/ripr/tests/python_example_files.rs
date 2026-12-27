//! Public-API cases for a change in a Python project's `examples/` folder
//! (#21428): demo code that no test uses is named as example code, and an
//! example that a test uses keeps its finding.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

#![cfg(feature = "lang-python")]

use ripr::app::{CheckInput, Mode, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-python-example-files-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        for folder in ["examples", "tests"] {
            std::fs::create_dir(scratch.0.join(folder)).map_err(|error| error.to_string())?;
        }
        Ok(scratch)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The report for a changed return value in `examples/app.py`, beside `test`.
fn report(test: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    scratch.write("pyproject.toml", "[project]\nname = \"demo\"\n")?;
    scratch.write("core.py", "def core():\n    return 1\n")?;
    scratch.write("examples/app.py", "def main():\n    return 2\n")?;
    scratch.write("tests/test_core.py", test)?;
    scratch.write(
        "change.diff",
        "diff --git a/examples/app.py b/examples/app.py\n--- a/examples/app.py\n+++ b/examples/app.py\n@@ -1,2 +1,2 @@\n def main():\n-    return 1\n+    return 2\n",
    )?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Fast,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())
}

fn finding_count(report: &Value) -> Result<usize, String> {
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    Ok(findings.len())
}

#[test]
fn a_changed_example_that_no_test_uses_is_named_as_example_code() -> Result<(), String> {
    let report = report("from core import core\n\n\ndef test_core():\n    assert core() == 1\n")?;
    assert_eq!(finding_count(&report)?, 0);
    let text = report.to_string();
    assert!(
        text.contains("are test or example files (example: 1)") && text.contains("examples/app.py"),
        "{text}"
    );
    Ok(())
}

#[test]
fn a_changed_example_that_a_test_uses_keeps_its_finding() -> Result<(), String> {
    let report = report("from examples import app\n\n\ndef test_app():\n    app.main()\n")?;
    assert_eq!(finding_count(&report)?, 1);
    Ok(())
}
