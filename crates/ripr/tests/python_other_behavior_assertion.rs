//! Public-API cases for a test that asserts, but on another behavior than the
//! changed one (#20254): every surface says the same thing about it.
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
            "ripr-python-other-behavior-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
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

/// The finding on the changed `raise` of `pick`, with `test` as its one test.
fn finding(test: &str) -> Result<Value, String> {
    let owner = "def pick(xs):\n    if xs:\n        return \"some\"\n    raise TypeError(xs)\n";
    let diff = "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -4,1 +4,1 @@\n-    raise ValueError(xs)\n+    raise TypeError(xs)\n";
    let scratch = Scratch::create()?;
    scratch.write("size.py", owner)?;
    scratch.write("tests/__init__.py", "")?;
    scratch.write(
        "tests/test_size.py",
        &format!("import pytest\nfrom size import pick\n\n\ndef test_pick():\n{test}"),
    )?;
    scratch.write("change.diff", diff)?;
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
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let findings = json["findings"].as_array().ok_or("missing findings")?;
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one finding: {json}"));
    };
    Ok(finding.clone())
}

fn has_cap(finding: &Value, code: &str) -> bool {
    finding["confidence_basis"]
        .as_array()
        .is_some_and(|caps| caps.iter().any(|cap| cap["code"] == code))
}

#[test]
fn an_exact_assertion_on_another_behavior_is_shown_ungraded() -> Result<(), String> {
    let found = finding("    assert pick([1]) == \"some\"\n")?;
    assert_eq!(found["classification"], "weakly_exposed");
    let row = &found["related_tests"][0];
    assert_eq!(row["oracle"], "assert pick([1]) == \"some\"", "{row}");
    assert_eq!(row["oracle_kind"], "exact_value");
    assert_eq!(row["oracle_strength"], "unknown");
    assert_eq!(row["miss"], "observation_unconfirmed");
    assert!(has_cap(&found, "observation_not_confirmed"), "{found}");
    assert!(!has_cap(&found, "oracle_below_strong"), "{found}");
    let card = &found["python_repair_card"];
    assert_eq!(
        card["recommended_test_shape"],
        "Add a pytest exception assertion for `raises TypeError`."
    );
    assert_eq!(
        card["suggested_assertion"],
        "with pytest.raises(TypeError): ..."
    );
    Ok(())
}

#[test]
fn a_weak_assertion_on_another_behavior_keeps_the_weak_assertion_cap() -> Result<(), String> {
    let found = finding("    assert pick([1])\n")?;
    let row = &found["related_tests"][0];
    assert_eq!(row["oracle"], "assert pick([1])", "{row}");
    assert_eq!(row["oracle_strength"], "smoke");
    assert!(has_cap(&found, "oracle_below_strong"), "{found}");
    Ok(())
}

#[test]
fn a_test_with_no_assertion_shows_none() -> Result<(), String> {
    let found = finding("    pick([1])\n")?;
    let row = &found["related_tests"][0];
    assert!(row["oracle"].as_str().is_none_or(str::is_empty), "{row}");
    assert_eq!(row["miss"], "no_assertion", "{row}");
    let shape = &found["python_repair_card"]["recommended_test_shape"];
    assert!(
        !shape
            .as_str()
            .is_some_and(|shape| shape.starts_with("Add a ")),
        "{shape}"
    );
    assert!(has_cap(&found, "oracle_below_strong"), "{found}");
    Ok(())
}

/// A weak assertion on the changed behavior is the reason for the cap, whatever
/// else the tests assert exactly: every other line of the finding names it.
#[test]
fn a_weak_matching_assertion_stays_the_reason_beside_an_exact_one() -> Result<(), String> {
    let weak = "    with pytest.raises(Exception):\n        pick([])\n";
    let exact = "    assert pick([1]) == \"some\"\n";
    for tests in [
        format!("{weak}{exact}"),
        format!("{weak}\n\ndef test_exact():\n{exact}"),
    ] {
        let found = finding(&tests)?;
        assert_eq!(found["classification"], "weakly_exposed", "{found}");
        assert!(has_cap(&found, "oracle_below_strong"), "{found}");
        assert!(!has_cap(&found, "observation_not_confirmed"), "{found}");
    }
    assert!(has_cap(&finding(weak)?, "oracle_below_strong"));
    Ok(())
}

#[test]
fn an_exception_assertion_is_still_the_one_to_strengthen() -> Result<(), String> {
    let found = finding("    with pytest.raises(Exception):\n        pick([])\n")?;
    assert_eq!(
        found["python_repair_card"]["recommended_test_shape"],
        "Strengthen the existing pytest exception assertion for `raises TypeError`.",
        "{found}"
    );
    Ok(())
}
