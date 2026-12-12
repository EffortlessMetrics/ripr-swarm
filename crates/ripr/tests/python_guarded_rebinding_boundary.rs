//! Public-API cases for a boundary change on a parameter the owner rebinds
//! only under a guard (#18203, shape B).
//!
//! `label(n, unit="B")` runs `if unit == "K": n = n // 1024` before the
//! changed `if n > 1:`. When no test call passes `"K"`, the rebinding never
//! runs and `n` is the call's literal, so an off-boundary input must read
//! `weakly_exposed` and an on-boundary input `exposed`. When a call can take
//! the rebinding, the reader does not place the operand.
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
            "ripr-python-guarded-rebinding-{}-{}",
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

const KILO: [&str; 2] = ["if unit == \"K\":", "    n = n // 1024"];

/// The classification of the one finding for the `if n > 1:` to
/// `if n >= 1:` edit of `label(n, unit="B")` whose body runs `setup` lines
/// before the guard, under a test whose body is the one line `test`.
fn verdict(setup: &[&str], test: &str) -> Result<String, String> {
    verdict_for_edit(setup, test, "    if n > 1:", "    if n >= 1:")
}

fn verdict_for_edit(
    setup: &[&str],
    test: &str,
    before: &str,
    after: &str,
) -> Result<String, String> {
    let setup: String = setup.iter().map(|line| format!("    {line}\n")).collect();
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
fn a_rebinding_no_call_takes_leaves_the_boundary_placeable() -> Result<(), String> {
    // Off the boundary: the test passes before and after the edit.
    let weak: [(&str, &[&str], &str); 4] = [
        ("the default unit", &KILO, "assert label(5) == \"one\""),
        (
            "a keyword unit",
            &KILO,
            "assert label(5, unit=\"M\") == \"one\"",
        ),
        (
            "a nested rebinding",
            &[
                "if unit == \"K\":",
                "    if n > 0:",
                "        n = n // 1024",
            ],
            "assert label(5) == \"one\"",
        ),
        (
            "an augmented rebinding",
            &["if unit == \"K\":", "    n //= 1024"],
            "assert label(5) == \"one\"",
        ),
    ];
    for (name, setup, test) in weak {
        assert_eq!(verdict(setup, test)?, "weakly_exposed", "{name}");
    }
    // On the boundary: the test tells the versions apart and keeps its credit.
    for (name, test) in [
        ("the default unit", "assert label(1) == \"1B\""),
        ("a keyword unit", "assert label(1, unit=\"M\") == \"1M\""),
    ] {
        assert_eq!(verdict(&KILO, test)?, "exposed", "{name}");
    }
    Ok(())
}

#[test]
fn a_rebinding_a_call_can_take_keeps_the_existing_reading() -> Result<(), String> {
    // Each owner can rebind `n` on the test's call, so the call's literal is
    // not the compared value and the reader does not place it. These are the
    // open rows of #18203: the verdict here is the one main already gives.
    let unread: [(&str, &[&str], &str); 5] = [
        (
            "the call takes the guard",
            &KILO,
            "assert label(1024, \"K\") == \"1K\"",
        ),
        (
            "an else branch rebinds too",
            &[
                "if unit == \"K\":",
                "    n = n // 1024",
                "else:",
                "    n = n + 0",
            ],
            "assert label(1) == \"1B\"",
        ),
        (
            "a second rebinding outside the guard",
            &["if unit == \"K\":", "    n = n // 1024", "n = n + 0"],
            "assert label(1) == \"1B\"",
        ),
        (
            "the guard parameter is rebound first",
            &["unit = \"K\"", "if unit == \"K\":", "    n = n // 1024"],
            "assert label(1024) == \"1K\"",
        ),
        (
            "a loop guard",
            &[
                "while unit == \"K\":",
                "    n = n // 1024",
                "    unit = \"B\"",
            ],
            "assert label(1) == \"1B\"",
        ),
    ];
    for (name, setup, test) in unread {
        assert_eq!(verdict(setup, test)?, "exposed", "{name}");
    }
    Ok(())
}

#[test]
fn widening_equality_does_not_require_an_equal_input() -> Result<(), String> {
    // Both assertions pass before the edit and fail after it. The default
    // unit skips the rebinding, and only the strict side changes branches.
    for (after, test) in [
        ("    if n <= 1:", "assert label(0) == \"0B\""),
        ("    if n >= 1:", "assert label(2) == \"2B\""),
    ] {
        assert_eq!(
            verdict_for_edit(&KILO, test, "    if n == 1:", after)?,
            "exposed",
            "{after}"
        );
    }
    Ok(())
}
