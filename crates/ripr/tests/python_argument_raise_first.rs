//! Public-API cases for an exception assertion whose expected message the
//! owner never raises, around a call that evaluates another call as an
//! argument (#18850).
//!
//! `with pytest.raises(ValueError, match="invalid literal"): check(int("x"))`
//! passes because `int("x")` raises before `check` runs, so an edit to a
//! guard inside `check` is not observed: the test passes before and after.
//! The finding must not read `exposed`. An assertion that matches one of the
//! owner's own messages is not withheld by this rule; with a call argument
//! the input is unread, so the boundary rule fails closed (#18095, #19864).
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
            "ripr-python-argument-raise-first-{}-{}",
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

const CLASS_OWNER: &str = "class Config:\n    def __init__(self, retries):\n";
const FUNCTION_OWNER: &str = "def check(retries):\n";
const NEGATIVE: &str = "raise ValueError(\"retries must not be negative\")";

/// The one finding for an edit of `owner` (the edited text) that replaced the
/// line `before` with `after`, under a test whose body is `test` lines.
fn finding_for(owner: &str, before: &str, after: &str, test: &[&str]) -> Result<Value, String> {
    let finding = any_finding_for(owner, before, after, test)?;
    if finding["canonical_gap"]["normalized_discriminator"] != "retries<-5" {
        return Err(format!("the finding must be the changed guard: {finding}"));
    }
    Ok(finding)
}

/// The one finding for an edit of `owner` that replaced the line `before`
/// with `after`, whichever line that is.
fn any_finding_for(owner: &str, before: &str, after: &str, test: &[&str]) -> Result<Value, String> {
    let line = owner
        .lines()
        .position(|text| text == after)
        .map(|at| at + 1)
        .ok_or("the owner must hold the changed line")?;
    let diff = format!(
        "diff --git a/config.py b/config.py\n--- a/config.py\n+++ b/config.py\n@@ -{line},1 +{line},1 @@\n-{before}\n+{after}\n"
    );
    let body: String = test.iter().map(|text| format!("    {text}\n")).collect();
    let scratch = Scratch::create()?;
    scratch.write("config.py", owner)?;
    scratch.write("tests/__init__.py", "")?;
    scratch.write(
        "tests/test_config.py",
        &format!(
            "import unittest\n\nimport pytest\n\nfrom config import *\n\n\ndef test_negative_retries():\n{body}"
        ),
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
    Ok(finding.clone())
}

/// The classification of the one finding for the `if retries < 0:` to
/// `if retries < -5:` edit of an owner that starts with `header` and raises
/// with `raise_line` under the guard, and whether its missing-check text
/// names the argument evaluated first. The test body is `test` lines.
fn verdict(header: &str, raise_line: &str, test: &[&str]) -> Result<(String, bool), String> {
    let indent = if header == CLASS_OWNER {
        "        "
    } else {
        "    "
    };
    let before = format!("{indent}if retries < 0:");
    let after = format!("{indent}if retries < -5:");
    let owner = format!(
        "{header}{after}\n{indent}    {raise_line}\n{indent}if retries > 10:\n{indent}    raise ValueError(\"retries too large\")\n{indent}return None\n"
    );
    let finding = finding_for(&owner, &before, &after, test)?;
    let named = finding["missing"].as_array().is_some_and(|lines| {
        lines.iter().any(|line| {
            line.as_str()
                .is_some_and(|text| text.contains("is evaluated first"))
        })
    });
    Ok((
        finding["classification"].as_str().unwrap_or("").to_string(),
        named,
    ))
}

#[test]
fn a_message_the_owner_never_raises_is_not_credited_past_an_argument_call() -> Result<(), String> {
    let cases: [(&str, &str, &[&str]); 4] = [
        (
            "the issue's constructor call",
            CLASS_OWNER,
            &[
                "with pytest.raises(ValueError, match=\"invalid literal\"):",
                "    Config(retries=int(\"x\"))",
            ],
        ),
        (
            "a function owner",
            FUNCTION_OWNER,
            &[
                "with pytest.raises(ValueError, match=\"invalid literal\"):",
                "    check(int(\"x\"))",
            ],
        ),
        (
            "a nested argument call",
            FUNCTION_OWNER,
            &[
                "with pytest.raises(ValueError, match=\"invalid literal\"):",
                "    check(abs(int(\"x\")))",
            ],
        ),
        (
            "a call in a keyword argument",
            FUNCTION_OWNER,
            &[
                "with pytest.raises(ValueError, match=\"invalid literal\"):",
                "    check(retries=int(\"x\"))",
            ],
        ),
    ];
    for (name, header, test) in cases {
        let (class, named) = verdict(header, NEGATIVE, test)?;
        assert_eq!((class.as_str(), named), ("weakly_exposed", true), "{name}");
    }
    Ok(())
}

#[test]
fn a_message_the_owner_raises_keeps_its_credit() -> Result<(), String> {
    // The pattern matches the changed guard's own message, so the argument
    // call does not decide where the error comes from.
    let literal: &[&str] = &[
        "with pytest.raises(ValueError, match=\"must not be negative\"):",
        "    Config(retries=-5)",
    ];
    assert_eq!(
        verdict(CLASS_OWNER, NEGATIVE, literal)?,
        ("exposed".to_string(), false)
    );
    // #19864: a constructor input the rows cannot read (`int("-3")`) places
    // nothing at the guard, so the finding fails closed as it does for a
    // function owner (#18095). The raise-first rule still names nothing:
    // the pattern matches the owner's own message.
    let through_call: &[&str] = &[
        "with pytest.raises(ValueError, match=\"must not be negative\"):",
        "    Config(retries=int(\"-3\"))",
    ];
    assert_eq!(
        verdict(CLASS_OWNER, NEGATIVE, through_call)?,
        ("weakly_exposed".to_string(), false)
    );
    let function_call: &[&str] = &[
        "with pytest.raises(ValueError, match=\"must not be negative\"):",
        "    check(int(\"-3\"))",
    ];
    assert_eq!(
        verdict(FUNCTION_OWNER, NEGATIVE, function_call)?,
        ("weakly_exposed".to_string(), false)
    );
    Ok(())
}

#[test]
fn an_unreadable_shape_keeps_the_existing_verdict() -> Result<(), String> {
    let foreign: &[&str] = &[
        "with pytest.raises(ValueError, match=\"invalid literal\"):",
        "    check(int(\"x\"))",
    ];
    // An f-string message is not a literal the pattern can be read against.
    let (_, named) = verdict(
        FUNCTION_OWNER,
        "raise ValueError(f\"retries must not be {retries}\")",
        foreign,
    )?;
    assert!(!named, "an f-string raise is not read");
    // Regex syntax in the pattern is not evaluated.
    let (_, named) = verdict(
        FUNCTION_OWNER,
        NEGATIVE,
        &[
            "with pytest.raises(ValueError, match=\"^invalid literal\"):",
            "    check(int(\"x\"))",
        ],
    )?;
    assert!(!named, "a regex pattern is not read");
    // Literal arguments: nothing is evaluated before the owner that can raise.
    let (_, named) = verdict(
        FUNCTION_OWNER,
        NEGATIVE,
        &[
            "with pytest.raises(ValueError, match=\"invalid literal\"):",
            "    check(-3)",
        ],
    )?;
    assert!(!named, "a literal argument is not read as another source");
    Ok(())
}

/// Review on #19091: the missing check names the message of the raise the
/// changed guard controls, whichever order the owner's guards come in, and
/// no message at all when the guard controls no single raise.
#[test]
fn the_missing_check_names_the_changed_guards_own_message() -> Result<(), String> {
    const RETRIES: &str =
        "    if retries < -5:\n        raise ValueError(\"retries must not be negative\")\n";
    const MODE: &str = "    if mode == \"x\":\n        raise ValueError(\"mode not supported\")\n";
    let test: &[&str] = &[
        "with pytest.raises(ValueError, match=\"invalid literal\"):",
        "    check(-5, int(\"x\"))",
    ];
    let named = |finding: &Value| -> Vec<String> {
        finding["missing_discriminators"]
            .as_array()
            .map(|facts| {
                facts
                    .iter()
                    .filter_map(|fact| fact["value"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    for (name, guards) in [
        ("the changed guard first", [RETRIES, MODE]),
        ("the changed guard last", [MODE, RETRIES]),
    ] {
        let owner = format!(
            "def check(retries, mode):\n{}{}    return None\n",
            guards[0], guards[1]
        );
        let finding = finding_for(&owner, "    if retries < 0:", "    if retries < -5:", test)?;
        assert_eq!(finding["classification"], "weakly_exposed", "{name}");
        assert_eq!(
            named(&finding),
            ["message \"retries must not be negative\""],
            "{name}"
        );
        let text = finding.to_string();
        assert!(!text.contains("mode not supported"), "{name}: {text}");
    }
    // The changed guard controls no raise of its own: no message is named.
    let owner = "def check(retries, mode):\n    if retries < -5:\n        mode = \"x\"\n    if mode == \"x\":\n        raise ValueError(\"mode not supported\")\n    return None\n";
    let finding = finding_for(owner, "    if retries < 0:", "    if retries < -5:", test)?;
    let text = finding.to_string();
    assert!(
        named(&finding)
            .iter()
            .all(|value| !value.starts_with("message ")),
        "{text}"
    );
    assert!(!text.contains("message \\\"mode not supported"), "{text}");
    Ok(())
}

/// #19721: a changed `raise` line. The new source carries only the new
/// message; a pattern that matches the old one fails after the edit, so it
/// discriminates and keeps its credit. A pattern that matches neither, past
/// an argument call that raises first, does not.
#[test]
fn a_changed_raise_line_counts_its_old_message() -> Result<(), String> {
    const OLD: &str = "raise ValueError(\"retries must be non-negative\")";
    let raise_line = |header: &str, test: &[&str]| -> Result<Value, String> {
        let indent = if header == CLASS_OWNER {
            "        "
        } else {
            "    "
        };
        let owner = format!(
            "{header}{indent}if retries < 0:\n{indent}    {NEGATIVE}\n{indent}return retries\n"
        );
        let finding = any_finding_for(
            &owner,
            &format!("{indent}    {OLD}"),
            &format!("{indent}    {NEGATIVE}"),
            test,
        )?;
        if finding["probe"]["family"] != "error_path" {
            return Err(format!("the finding must be the changed raise: {finding}"));
        }
        Ok(finding)
    };
    let foreign: &[&str] = &[
        "with pytest.raises(ValueError, match=\"invalid literal\"):",
        "    check(int(\"x\"))",
    ];
    let finding = raise_line(FUNCTION_OWNER, foreign)?;
    assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
    assert!(
        finding.to_string().contains("is evaluated first"),
        "{finding}"
    );
    assert!(
        finding["missing_discriminators"]
            .as_array()
            .is_some_and(|facts| facts
                .iter()
                .any(|fact| fact["value"] == "message \"retries must not be negative\"")),
        "the changed raise's message is named: {finding}"
    );
    let method: &[&str] = &[
        "with pytest.raises(ValueError, match=\"invalid literal\"):",
        "    Config(retries=int(\"x\"))",
    ];
    let finding = raise_line(CLASS_OWNER, method)?;
    assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
    // A pattern that matches the old message or the new one names the
    // owner's own raise: the argument call does not decide the source.
    for (name, pattern) in [
        ("the old message", "must be non-negative"),
        ("the new message", "must not be negative"),
    ] {
        let test = [
            format!("with pytest.raises(ValueError, match=\"{pattern}\"):"),
            "    check(int(\"-3\"))".to_string(),
        ];
        let test: Vec<&str> = test.iter().map(String::as_str).collect();
        let finding = raise_line(FUNCTION_OWNER, &test)?;
        assert_eq!(finding["classification"], "exposed", "{name}: {finding}");
    }
    // Literal arguments: nothing is evaluated before the owner that can raise.
    let literal: &[&str] = &[
        "with pytest.raises(ValueError, match=\"invalid literal\"):",
        "    check(-3)",
    ];
    let finding = raise_line(FUNCTION_OWNER, literal)?;
    assert!(
        !finding.to_string().contains("is evaluated first"),
        "{finding}"
    );
    Ok(())
}
