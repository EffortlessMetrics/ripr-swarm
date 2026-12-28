//! #22074. The same final source can put a condition around an old body or
//! add the entire arm. Check the header itself, even when a fallthrough
//! finding already asks for a different input.

#![cfg(feature = "lang-python")]

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;
use serde_json::Value;
use std::error::Error;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const OLD: &str = "def pick(n):\n    return 'a'\n";
const NEW: &str = "def pick(n):\n    if n <= 5:\n        return 'a'\n    return 'c'\n";
const BOUND: &str = "assert pick(5) == 'a'";
const GT: &str = "assert pick(6) == 'c'";

fn test(root: &Path, assertions: &str) -> Result<()> {
    let body: String = assertions
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect();
    fs::write(
        root.join("tests/test_pick.py"),
        format!("from pick import pick\n\ndef test_pick():\n{body}"),
    )?;
    Ok(())
}

fn commit(root: &Path, message: &str) -> Result<()> {
    fixture_git_ok(
        root,
        &[
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qam",
            message,
        ],
    )?;
    Ok(())
}

fn repository(old: &str, new: &str, assertions: &str) -> Result<TempDir> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("tests"))?;
    fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"python\"]\n",
    )?;
    fs::write(root.join("pick.py"), old)?;
    test(root, assertions)?;
    fixture_git_ok(root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(root, &["add", "-A"])?;
    commit(root, "base")?;
    fs::write(root.join("pick.py"), new)?;
    commit(root, "change")?;
    Ok(dir)
}

fn ripr(root: &Path, args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()?)
}

fn header(root: &Path, line: usize) -> Result<Value> {
    let output = ripr(root, &["check", "--base", "HEAD~1", "--format", "json"])?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout)?;
    let matches: Vec<_> = report["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter(|finding| {
            let probe = &finding["probe"];
            probe["family"] == "predicate" && probe["file"] == "pick.py" && probe["line"] == line
        })
        .collect();
    assert_eq!(matches.len(), 1, "expected one predicate at pick.py:{line}");
    Ok(matches[0].clone())
}

fn check(
    old: &str,
    new: &str,
    line: usize,
    assertions: &str,
    expected: &str,
    asked: &str,
) -> Result<()> {
    let repo = repository(old, new, assertions)?;
    let found = header(repo.path(), line)?;
    let context = format!("{old} -> {new} with {assertions}");
    assert_eq!(found["classification"], expected, "{context}");
    let inputs = found["activation"]["missing_discriminators"]
        .as_array()
        .ok_or("missing inputs")?;
    assert_eq!(
        inputs.len(),
        usize::from(!asked.is_empty()),
        "{context}: {inputs:?}"
    );
    if !asked.is_empty() {
        assert_eq!(inputs[0]["value"], asked, "{context}");
    }
    Ok(())
}

#[test]
fn the_old_body_decides_whether_the_bound_is_enough() -> Result<()> {
    let old_assignment = "def pick(n):\n    y = 'a'\n    return y\n";
    let new_assignment =
        "def pick(n):\n    y = 'c'\n    if n >= 5:\n        y = 'a'\n    return y\n";
    for (old, new, line, other) in [
        (OLD, NEW, 2, "n == 6"),
        (old_assignment, new_assignment, 3, "n == 4"),
    ] {
        check(old, new, line, BOUND, "weakly_exposed", other)?;
        // Only the base changes. These two arms are entirely new.
        check(&old.replace("'a'", "'c'"), new, line, BOUND, "exposed", "")?;
    }
    // A comparison edit, a strict wrapper and a whole strict arm retain
    // their own boundary rules.
    check(&NEW.replace("<=", "<"), NEW, 2, BOUND, "exposed", "")?;
    let strict = NEW.replace("<=", "<");
    check(OLD, &strict, 2, "assert pick(5) == 'c'", "exposed", "")?;
    check(
        &OLD.replace("'a'", "'c'"),
        &strict,
        2,
        "assert pick(5) == 'c'",
        "weakly_exposed",
        "n == 4",
    )?;
    Ok(())
}

#[test]
fn both_operand_orders_need_the_bound_and_a_call_that_skips_the_old_body() -> Result<()> {
    for (condition, outside, far) in [
        ("n <= 5", 6, 10),
        ("5 >= n", 6, 10),
        ("n >= 5", 4, 0),
        ("5 <= n", 4, 0),
    ] {
        let new = NEW.replace("n <= 5", condition);
        check(
            OLD,
            &new,
            2,
            BOUND,
            "weakly_exposed",
            &format!("n == {outside}"),
        )?;
        let other = format!("assert pick({far}) == 'c'");
        check(OLD, &new, 2, &other, "weakly_exposed", "n == 5")?;
        check(OLD, &new, 2, &format!("{BOUND}\n{other}"), "exposed", "")?;
    }
    Ok(())
}

#[test]
fn the_other_call_must_reach_the_header_and_be_observed() -> Result<()> {
    let earlier = "    if n == 6:\n        return 'x'\n";
    let add = |s: &str| s.replacen("    ", &format!("{earlier}    "), 1);
    let taken = format!("{BOUND}\nassert pick(6) == 'x'");
    check(&add(OLD), &add(NEW), 4, &taken, "weakly_exposed", "n == 7")?;
    check(
        &add(OLD),
        &add(NEW),
        4,
        &format!("{taken}\nassert pick(7) == 'c'"),
        "exposed",
        "",
    )?;
    check(
        OLD,
        NEW,
        2,
        &format!("pick(6)\n{BOUND}"),
        "weakly_exposed",
        "n == 6",
    )?;
    let prior = format!("def pick(n):\n{earlier}    else:\n        return 'a'\n");
    let after =
        format!("def pick(n):\n{earlier}    elif n <= 5:\n        return 'a'\n    return 'c'\n");
    check(&prior, &after, 4, BOUND, "weakly_exposed", "n == 7")?;
    Ok(())
}

#[test]
fn one_request_names_both_inputs_and_only_the_complete_edit_closes() -> Result<()> {
    let start = "assert pick(4) == 'a'";
    let pair = format!("{BOUND}\n{GT}");
    for (added, missing) in [
        (BOUND, Some("n == 6")),
        (GT, Some("n == 5")),
        (pair.as_str(), None),
    ] {
        let repo = repository(OLD, NEW, start)?;
        let root = repo.path();
        let found = header(root, 2)?;
        let id = found["canonical_gap_id"].as_str().ok_or("missing gap ID")?;
        let before = ripr(
            root,
            &[
                "agent", "repair", "--gap-id", id, "--base", "HEAD~1", "--phase", "before",
            ],
        )?;
        assert!(before.status.success(), "{before:?}");
        let request = String::from_utf8(before.stdout)?;
        assert!(
            request
                .lines()
                .any(|s| s.trim() == "missing discriminator: n == 5 and 6, one assertion each"),
            "{request}"
        );
        let attempt = request
            .split_once("--attempt ")
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .ok_or("missing attempt")?;
        test(root, &format!("{start}\n{added}"))?;
        commit(root, "test")?;
        let after = ripr(root, &["continue", "--attempt", attempt])?;
        let text = format!(
            "{}{}",
            String::from_utf8(after.stdout)?,
            String::from_utf8(after.stderr)?
        );
        if let Some(missing) = missing {
            assert!(
                !after.status.success()
                    && text.contains("still reads `weakly_exposed`")
                    && text.contains(missing),
                "{text}"
            );
        } else {
            assert!(
                after.status.success() && text.contains("closed: weakly_exposed -> exposed"),
                "{text}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_diagnostic_is_not_the_other_assertion() -> Result<()> {
    for body in [
        "assert pick(5) == 'a', pick(6)",
        "assert pick(5) == 'a', (\n    pick(6)\n)",
        "assert pick(5) == 'a'; pick(6)",
        "assert pick(5) == 'a'\nassert pick(4) == 'a'",
    ] {
        check(OLD, NEW, 2, body, "weakly_exposed", "n == 6")?;
    }
    // Two observed calls can also share an assertion and carry a message.
    check(
        OLD,
        NEW,
        2,
        "assert (pick(5), pick(6)) == ('a', 'c'), 'pair'",
        "exposed",
        "",
    )?;
    Ok(())
}

#[test]
fn the_request_uses_a_reachable_call_and_only_a_value_that_can_differ() -> Result<()> {
    let setup = |s: &str| s.replace("(n):", "(n, skip):\n    if skip:\n        return 'z'");
    check(
        &setup(OLD),
        &setup(NEW),
        4,
        "assert pick(6, True) == 'z'\nassert pick(5, False) == 'a'",
        "weakly_exposed",
        "n == 6",
    )?;
    let old = OLD.replace("'a'", "n");
    let new = NEW.replace("'a'", "n").replace("'c'", "6");
    check(
        &old,
        &new,
        2,
        "assert pick(5) == 5\nassert pick(6) == 6",
        "weakly_exposed",
        "n == 7",
    )?;
    check(
        &old,
        &new,
        2,
        "assert pick(5) == 5\nassert pick(7) == 6",
        "exposed",
        "",
    )?;
    check(
        OLD,
        NEW,
        2,
        "pick(4)",
        "weakly_exposed",
        "n == 5 and 6, one assertion each",
    )?;
    Ok(())
}
