//! A numeric ordering guard under an exact `is None` pin (#19071).
//!
//! `if amount >= 5: return None` edited to `amount > 5` flips
//! `assert limit(5) is None` (pytest goes red) and leaves
//! `assert limit(9) is None` unchanged. The pin interpreter must read the
//! ordering guard and the `return amount` arm instead of leaving the pin
//! unresolved: the on-boundary row is exposed, and the off-boundary row stays
//! below exposed with the `amount == 5` discriminator it needs.
#![cfg(feature = "lang-python")]

use ripr::config::RiprConfig;
use ripr::domain::{Finding, LanguageId};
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

const GUARD: &str = "    if amount >= 5:";

/// The finding on the guard line after `>=` becomes `>`.
fn finding(arm: &str, call: &str) -> Result<Finding, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-py-none-numeric-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(repo.root.join(directory))
            .map_err(|error| format!("mkdir {directory}: {error}"))?;
    }
    let source =
        format!("def limit(amount):\n    if amount > 5:\n        return None\n    {arm}\n");
    let test = format!(
        "from src.limits import limit\n\n\ndef test_limit():\n    assert limit({call}) is None\n"
    );
    let diff = format!(
        "diff --git a/src/limits.py b/src/limits.py\nindex 1111111..2222222 100644\n--- a/src/limits.py\n+++ b/src/limits.py\n@@ -2,1 +2,1 @@\n-{GUARD}\n+    if amount > 5:\n"
    );
    let files = [
        ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
        ("src/__init__.py", ""),
        ("src/limits.py", source.as_str()),
        ("tests/test_limits.py", test.as_str()),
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
    let mut found: Vec<Finding> = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == 2)
        .collect();
    match (found.pop(), found.is_empty()) {
        (Some(one), true) => Ok(one),
        (one, _) => Err(format!(
            "premise: one finding on the guard line, got {}",
            found.len() + usize::from(one.is_some())
        )),
    }
}

fn names_the_boundary(finding: &Finding) -> bool {
    finding
        .activation
        .missing_discriminators
        .iter()
        .any(|missing| missing.value.contains("amount == 5"))
}

#[test]
fn an_on_boundary_none_pin_is_exposed() -> Result<(), String> {
    for arm in ["return amount", "return 1"] {
        let found = finding(arm, "5")?;
        assert_eq!(found.class, ExposureClass::Exposed, "{arm}: {found:?}");
    }
    Ok(())
}

#[test]
fn an_off_boundary_none_pin_keeps_the_boundary_discriminator() -> Result<(), String> {
    for arm in ["return amount", "return 1"] {
        let found = finding(arm, "9")?;
        assert_eq!(
            found.class,
            ExposureClass::WeaklyExposed,
            "{arm}: {found:?}"
        );
        assert!(names_the_boundary(&found), "{arm}: {found:?}");
    }
    Ok(())
}

#[test]
fn an_unreadable_argument_or_arm_stays_below_exposed() -> Result<(), String> {
    // A string argument makes the ordering raise TypeError; a computed arm
    // is not a literal result. Neither may be read as a None flip.
    for (arm, call) in [("return amount", "'5'"), ("return amount + 0", "5")] {
        let found = finding(arm, call)?;
        assert_ne!(found.class, ExposureClass::Exposed, "{arm} / {call}");
    }
    Ok(())
}

/// The test followed on both sides of the edit passes on one and fails on the
/// other, so a computed argument on the boundary earns the credit.
#[test]
fn a_computed_argument_on_the_boundary_is_exposed() -> Result<(), String> {
    let found = finding("return amount", "5.0 + 0")?;
    assert_eq!(found.class, ExposureClass::Exposed, "{found:?}");
    Ok(())
}
