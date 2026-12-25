//! Public-API cases for a boundary change on a parameter the owner rebinds
//! by closed integer arithmetic first (#20310).
//!
//! `label(n, unit="B")` runs `n -= 1` before the changed `if n > 1:`. The
//! compared value is the call's literal minus one, so a call whose shifted
//! value gives the old and the new comparison the same result must read
//! `weakly_exposed`, and a call whose shifted value sits on the boundary
//! keeps `exposed`. Any other rebinding keeps the reading main already gives.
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
            "ripr-python-leading-shift-{}-{}",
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

/// The classification of the one finding for the `if n > 1:` to
/// `if n >= 1:` edit of `label(n, unit="B")` whose body runs `setup` lines
/// before the guard, under a test whose body is the one line `test`.
fn verdict(setup: &[&str], test: &str) -> Result<String, String> {
    let setup: String = setup.iter().map(|line| format!("    {line}\n")).collect();
    let before = "    if n > 1:";
    let after = "    if n >= 1:";
    let owner = format!(
        "def label(n, unit=\"B\"):\n{setup}{after}\n        return \"one\"\n    return f\"{{n}}{{unit}}\"\n"
    );
    let line = owner
        .lines()
        .position(|text| text == after)
        .map(|at| at + 1)
        .ok_or("the owner must hold the changed line")?;
    let diff = format!(
        "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -{line},1 +{line},1 @@\n-{before}\n+{after}\n"
    );
    let scratch = Scratch::create()?;
    scratch.write("size.py", &owner)?;
    scratch.write("tests/__init__.py", "")?;
    scratch.write(
        "tests/test_size.py",
        &format!("from size import label\n\n\ndef test_label():\n    {test}\n"),
    )?;
    scratch.write("change.diff", &diff)?;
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
    Ok(finding["classification"].as_str().unwrap_or("").to_string())
}

#[test]
fn a_leading_constant_shift_places_the_call_value() -> Result<(), String> {
    // Off the boundary after the shift: the test passes before and after.
    let weak: [(&str, &[&str], &str); 9] = [
        ("above the bound", &["n -= 1"], "assert label(5) == \"one\""),
        ("below the bound", &["n -= 1"], "assert label(1) == \"0B\""),
        (
            "the unshifted value is the bound",
            &["n -= 3"],
            "assert label(1) == \"-2B\"",
        ),
        (
            "an added constant",
            &["n += 2"],
            "assert label(5) == \"one\"",
        ),
        (
            "after a docstring",
            &["\"\"\"Label a size.\"\"\"", "n -= 1"],
            "assert label(5) == \"one\"",
        ),
        ("a scaled value", &["n *= 2"], "assert label(5) == \"one\""),
        (
            "a plain assignment",
            &["n = n * 3 - 1"],
            "assert label(5) == \"one\"",
        ),
        (
            "a clamp above the bound",
            &["n = max(0, min(n, 100)) // 10"],
            "assert label(55) == \"one\"",
        ),
        (
            "a clamp below the bound",
            &["n = max(0, min(n, 100)) // 10"],
            "assert label(-7) == \"0B\"",
        ),
    ];
    for (name, setup, test) in weak {
        assert_eq!(verdict(setup, test)?, "weakly_exposed", "{name}");
    }
    // On the boundary after the shift: the test tells the versions apart.
    for (name, setup, test) in [
        (
            "a subtracted constant",
            "n -= 1",
            "assert label(2) == \"1B\"",
        ),
        ("an added constant", "n += 2", "assert label(-1) == \"1B\""),
        (
            "a floor division",
            "n = n // 5",
            "assert label(7) == \"1B\"",
        ),
        (
            "a floor division of a negative value",
            "n = -n // 2",
            "assert label(-2) == \"1B\"",
        ),
    ] {
        assert_eq!(verdict(&[setup], test)?, "exposed", "{name}");
    }
    Ok(())
}

#[test]
fn any_other_rebinding_keeps_the_existing_reading() -> Result<(), String> {
    // The reader computes none of these values, so the verdict is the one
    // main already gives: the oracle verdict with its named limitation.
    let unread: [(&str, &[&str], &str); 8] = [
        ("a power", &["n **= 2"], "assert label(5) == \"one\""),
        (
            "a true division",
            &["n = n / 2"],
            "assert label(5) == \"one\"",
        ),
        (
            "a call the reader does not know",
            &["n = round(n)"],
            "assert label(5) == \"one\"",
        ),
        (
            "a second rebinding",
            &["n -= 1", "n += 0"],
            "assert label(5) == \"one\"",
        ),
        (
            "a shift by a name",
            &["n -= len(unit)"],
            "assert label(5) == \"one\"",
        ),
        ("a float shift", &["n -= 1.5"], "assert label(5) == \"one\""),
        (
            "a shift that is not the first statement",
            &["unit = unit.upper()", "n -= 1"],
            "assert label(5) == \"one\"",
        ),
        (
            "a shift in a loop",
            &["for _ in range(2):", "    n -= 1"],
            "assert label(5) == \"one\"",
        ),
    ];
    for (name, setup, test) in unread {
        assert_eq!(verdict(setup, test)?, "exposed", "{name}");
    }
    Ok(())
}
