//! Public-API cases for an added `if` header that no related test input makes
//! true (#21599).
//!
//! Each refusal has a control: the same edit with an input that makes the
//! condition true, or with a body that is not all new code, keeps its class.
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
            "ripr-python-added-condition-{}-{}",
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

/// One hunk between the common head and tail of the two sources.
fn diff(old: &str, new: &str) -> String {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let removed = &old[head..old.len() - tail];
    let added = &new[head..new.len() - tail];
    let body: String = removed
        .iter()
        .map(|line| format!("-{line}\n"))
        .chain(added.iter().map(|line| format!("+{line}\n")))
        .collect();
    let start = |count: usize| if count == 0 { head } else { head + 1 };
    format!(
        "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -{},{} +{},{} @@\n{body}",
        start(removed.len()),
        removed.len(),
        start(added.len()),
        added.len()
    )
}

/// The findings for the edit `old` -> `new` of `size.py` under one test body.
fn findings(old: &str, new: &str, test: &str) -> Result<Vec<Value>, String> {
    let scratch = Scratch::create()?;
    scratch.write("size.py", new)?;
    scratch.write("tests/__init__.py", "")?;
    scratch.write("tests/test_size.py", &format!("import pytest\n{test}"))?;
    scratch.write("change.diff", &diff(old, new))?;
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
    json["findings"]
        .as_array()
        .cloned()
        .ok_or_else(|| "missing findings".to_string())
}

/// The finding on the changed line holding `text`.
fn finding(old: &str, new: &str, text: &str, test: &str) -> Result<Value, String> {
    let line = new
        .lines()
        .position(|line| line.contains(text))
        .map(|at| at + 1)
        .ok_or("the new source must hold the changed line")?;
    findings(old, new, test)?
        .into_iter()
        .find(|finding| finding["probe"]["line"].as_u64() == Some(line as u64))
        .ok_or_else(|| format!("no finding on line {line}"))
}

fn test_of(lines: &[&str]) -> String {
    let body: String = lines.iter().map(|line| format!("    {line}\n")).collect();
    format!("from size import f\n\n\ndef test_f():\n{body}")
}

fn class_of(old: &str, new: &str, text: &str, test: &[&str]) -> Result<Value, String> {
    finding(old, new, text, &test_of(test))
}

/// The header must not read `exposed`, and must name the condition as the
/// missing input.
fn refused(old: &str, new: &str, test: &[&str], condition: &str) -> Result<(), String> {
    let finding = class_of(old, new, "if ", test)?;
    let named = finding["missing_discriminators"]
        .to_string()
        .contains(condition)
        || finding["missing"].to_string().contains(condition);
    if finding["classification"] != "weakly_exposed" || !named {
        return Err(format!(
            "expected a refusal naming `{condition}`: {finding}"
        ));
    }
    Ok(())
}

fn credited(old: &str, new: &str, test: &[&str]) -> Result<(), String> {
    let finding = class_of(old, new, "if ", test)?;
    if finding["classification"] != "exposed" {
        return Err(format!("expected exposed for {test:?}: {finding}"));
    }
    Ok(())
}

const OLD: &str = "def f(values, limit=0):\n    return sum(values)\n";
const NEW: &str =
    "def f(values, limit=0):\n    if limit > 2:\n        return -1\n    return sum(values)\n";

#[test]
fn an_added_condition_no_input_makes_true_is_not_credited() -> Result<(), String> {
    refused(OLD, NEW, &["assert f([1, 2, 3], 2) == 6"], "limit > 2")?;
    // The default leaves it false too.
    refused(OLD, NEW, &["assert f([1, 2, 3]) == 6"], "limit > 2")?;
    // A conjunction is false when one readable operand is.
    let and = NEW.replace("limit > 2", "limit > 2 and len(values) > limit");
    refused(OLD, &and, &["assert f([1, 2, 3]) == 6"], "limit > 2")?;
    // A keyword-only parameter added with the condition.
    let old = "def f(values):\n    return sum(values)\n";
    let new = "def f(values, *, limit=None):\n    if limit is not None:\n        raise ValueError('limit')\n    return sum(values)\n";
    refused(old, new, &["assert f([1, 2, 3]) == 6"], "limit is not None")
}

#[test]
fn an_input_that_makes_the_added_condition_true_keeps_credit() -> Result<(), String> {
    credited(
        OLD,
        NEW,
        &[
            "assert f([1, 2, 3], 2) == 6",
            "assert f([1, 2, 3], 3) == -1",
        ],
    )
}

/// A body of moved old code stops running for the observed inputs, and an
/// `else` arm starts running for them, so a test can notice either.
#[test]
fn an_added_condition_around_old_code_or_with_an_else_arm_keeps_the_verdict() -> Result<(), String>
{
    let old = "def f(values, limit=0):\n    values = values[:2]\n    return sum(values)\n";
    let new = "def f(values, limit=0):\n    if limit > 2:\n        values = values[:2]\n    return sum(values)\n";
    credited(old, new, &["assert f([1, 2, 3]) == 6"])?;
    let new = "def f(values, limit=0):\n    if limit > 2:\n        return -1\n    else:\n        values = values[:2]\n    return sum(values)\n";
    credited(OLD, new, &["assert f([1, 2, 3]) == 3"])
}

/// An owner that calls itself can pass an input no test spells.
#[test]
fn an_added_condition_in_a_recursive_owner_keeps_the_verdict() -> Result<(), String> {
    let old = "def f(values, limit=0):\n    if not values:\n        return 0\n    return values[0] + f(values[1:], 3)\n";
    let new = "def f(values, limit=0):\n    if limit > 2:\n        return 99\n    if not values:\n        return 0\n    return values[0] + f(values[1:], 3)\n";
    credited(old, new, &["assert f([1, 2]) == 100"])
}
