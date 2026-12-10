//! Review controls for the exact `is None` pin (#18100 J2).
//!
//! A guard edit that makes the call raise `unittest.SkipTest` turns
//! `assert validate('US') is None` into a skipped test, not a failing one,
//! so the raise is no observed difference. Only an ordinary builtin failure
//! (`ValueError('..')`) counts; the reported `SkipTest` shape and its near
//! misses stay below `exposed`.
#![cfg(feature = "lang-python")]

use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace_with_config};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const TEST: &str = "from src.validation import validate\n\n\ndef test_validate():\n    assert validate('US') is None\n";

/// The class of the finding on the guard line after `'CA'` becomes `'US'`
/// above `raise`.
fn class(raise: &str, prelude: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-py-none-skip-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(repo.root.join(directory))
            .map_err(|error| format!("mkdir {directory}: {error}"))?;
    }
    let source = format!(
        "import unittest\nimport pytest\n{prelude}\n\nclass Unavailable(unittest.SkipTest):\n    pass\n\n\ndef validate(region):\n    if region == 'US':\n        {raise}\n    return None\n"
    );
    let line = source
        .lines()
        .position(|text| text == "    if region == 'US':")
        .map(|at| at + 1)
        .ok_or("premise: the guard line exists")?;
    let diff = format!(
        "diff --git a/src/validation.py b/src/validation.py\nindex 1111111..2222222 100644\n--- a/src/validation.py\n+++ b/src/validation.py\n@@ -{line},1 +{line},1 @@\n-    if region == 'CA':\n+    if region == 'US':\n"
    );
    let files = [
        ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
        ("src/__init__.py", ""),
        ("src/validation.py", source.as_str()),
        ("tests/test_validation.py", TEST),
        ("diff.patch", diff.as_str()),
    ];
    for (path, text) in files {
        std::fs::write(repo.root.join(path), text)
            .map_err(|error| format!("write {path}: {error}"))?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let output = check_workspace_with_config(
        CheckInput {
            root: repo.root.clone(),
            base: None,
            diff_file: Some(repo.root.join("diff.patch")),
            mode: Mode::Draft,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    let found: Vec<ExposureClass> = output
        .findings
        .iter()
        .filter(|finding| finding.probe.location.line == line)
        .map(|finding| finding.class.clone())
        .collect();
    match found.as_slice() {
        [one] => Ok(one.clone()),
        _ => Err(format!(
            "premise: one finding on line {line}: {found:?}; all: {:?}",
            output
                .findings
                .iter()
                .map(|finding| (
                    finding.probe.location.file.clone(),
                    finding.probe.location.line
                ))
                .collect::<Vec<_>>()
        )),
    }
}

#[test]
fn an_ordinary_builtin_raise_is_observed_and_a_skip_raise_is_not() -> Result<(), String> {
    // Control: `ValueError` fails the pin after the edit and not before.
    assert_eq!(
        class("raise ValueError('region unavailable')", "")?,
        ExposureClass::Exposed
    );
    for raise in [
        "raise unittest.SkipTest('region unavailable')",
        "raise Unavailable('region unavailable')",
        "raise pytest.skip.Exception('region unavailable')",
        "raise ValueError(str(region))",
        "raise SystemExit(0)",
    ] {
        let found = class(raise, "")?;
        assert_ne!(found, ExposureClass::Exposed, "{raise}");
    }
    // A module that rebinds the builtin name can make it a skip.
    let found = class(
        "raise ValueError('region unavailable')",
        "ValueError = unittest.SkipTest",
    )?;
    assert_ne!(found, ExposureClass::Exposed, "rebound ValueError");
    Ok(())
}
