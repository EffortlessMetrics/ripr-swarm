//! #22074. The same final source can put a condition around an old body or
//! add the entire arm. Check the header itself, even when a fallthrough
//! finding already asks for a different input.

#![cfg(feature = "lang-python")]

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;
use ripr::app::{CheckInput, OutputFormat, check_workspace_with_config, render_check};
use ripr::cli::{CommandError, run};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use serde_json::Value;
use std::error::Error;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const OLD: &str = "def pick(n):\n    return 'a'\n";
const NEW: &str = "def pick(n):\n    if n <= 5:\n        return 'a'\n    return 'c'\n";
const BOUND: &str = "assert pick(5) == 'a'";
const GT: &str = "assert pick(6) == 'c'";

fn pytest(assertions: &str) -> String {
    let body: String = assertions
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect();
    format!("from pick import pick\n\ndef test_pick():\n{body}")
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

fn repository(old: &str, new: &str, test: &str) -> Result<TempDir> {
    with_files(old, new, test, &[])
}

fn with_files(old: &str, new: &str, test: &str, files: &[(&str, &str)]) -> Result<TempDir> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("tests"))?;
    fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"python\"]\n",
    )?;
    fs::write(root.join("pick.py"), old)?;
    fs::write(root.join("tests/test_pick.py"), test)?;
    for (name, body) in files {
        fs::write(root.join(name), body)?;
    }
    fixture_git_ok(root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(root, &["add", "-A"])?;
    commit(root, "base")?;
    fs::write(root.join("pick.py"), new)?;
    commit(root, "change")?;
    Ok(dir)
}

fn header(root: &Path, line: usize) -> Result<Value> {
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let output = check_workspace_with_config(
        CheckInput {
            root: root.to_path_buf(),
            base: Some("HEAD~1".to_owned()),
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    let report: Value = serde_json::from_str(&render_check(&output, &OutputFormat::Json)?)?;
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
    let repo = repository(old, new, &pytest(assertions))?;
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
        let inline = new.replace(":\n        ", ": ");
        check(old, &inline, line, BOUND, "weakly_exposed", other)?;
        let input = if other == "n == 6" { 6 } else { 4 };
        let both = format!("{BOUND}\nassert pick({input}) == 'c'");
        check(old, &inline, line, &both, "exposed", "")?;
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
fn an_explicit_else_or_the_end_of_a_chain_can_give_the_old_result() -> Result<()> {
    let prior = "def pick(n):\n    if n == 0:\n        return 'z'\n";
    let narrowed = format!("{prior}    elif n <= 5:\n        return n\n");
    let old = format!("{prior}    else:\n        return n\n");
    let otherwise = "    else:\n        return 6\n";
    for (before, new, line) in [
        (
            "def pick(n):\n    return n\n",
            format!("def pick(n):\n    if n <= 5:\n        return n\n{otherwise}"),
            2,
        ),
        (&old, format!("{narrowed}    return 6\n"), 4),
        (&old, format!("{narrowed}{otherwise}"), 4),
    ] {
        let bound = "assert pick(5) == 5";
        for assertions in [bound.to_string(), format!("{bound}\nassert pick(6) == 6")] {
            check(before, &new, line, &assertions, "weakly_exposed", "n == 7")?;
        }
        check(
            before,
            &new,
            line,
            &format!("{bound}\nassert pick(7) == 6"),
            "exposed",
            "",
        )?;
    }
    Ok(())
}

#[test]
fn the_returned_local_can_keep_the_old_value_on_the_other_path() -> Result<()> {
    let local = "def pick(n):\n    y = n\n    return y\n";
    let direct = "def pick(n):\n    return n\n";
    let initial = "def pick(n):\n    y = 6\n    if n <= 5:\n        y = n\n    return y\n";
    let adjacent = initial.replace("return y", "return y + 0");
    let otherwise =
        "def pick(n):\n    if n <= 5:\n        y = n\n    else:\n        y = 6\n    return y\n";
    let early = otherwise.replace("y = 6", "return 6");
    let late = otherwise.replace("y = n", "return n");
    let bound = "assert pick(5) == 5";
    for (old, new, line) in [
        (local, initial, 3),
        (local, &adjacent, 3),
        (local, otherwise, 2),
        (local, &early, 2),
        (direct, &late, 2),
    ] {
        for assertions in [bound.to_string(), format!("{bound}\nassert pick(6) == 6")] {
            check(old, new, line, &assertions, "weakly_exposed", "n == 7")?;
        }
        check(
            old,
            new,
            line,
            &format!("{bound}\nassert pick(7) == 6"),
            "exposed",
            "",
        )?;
    }
    let reversed = initial
        .replace("n <= 5", "5 <= n")
        .replace("y = 6", "y = 4");
    check(
        local,
        &reversed,
        3,
        &format!("{bound}\nassert pick(4) == 4"),
        "weakly_exposed",
        "n == 3",
    )?;
    check(
        local,
        &reversed,
        3,
        &format!("{bound}\nassert pick(3) == 4"),
        "exposed",
        "",
    )?;
    Ok(())
}

#[test]
fn a_following_elif_can_decide_which_input_changes_the_result() -> Result<()> {
    let old = "def pick(n):\n    return n\n";
    let new = "def pick(n):\n    if n <= 5:\n        return n\n    elif n == 6:\n        return 6\n    return 0\n";
    let bound = "assert pick(5) == 5";
    check(old, new, 2, bound, "weakly_exposed", "n == 7")?;
    check(
        old,
        new,
        2,
        &format!("{bound}\nassert pick(6) == 6"),
        "weakly_exposed",
        "n == 7",
    )?;
    check(
        old,
        new,
        2,
        &format!("{bound}\nassert pick(7) == 0"),
        "exposed",
        "",
    )?;

    let changed = new
        .replace("return 6", "return 7")
        .replace("return 0", "return 6");
    check(old, &changed, 2, bound, "weakly_exposed", "n == 6")?;
    check(
        old,
        &changed,
        2,
        &format!("{bound}\nassert pick(6) == 7"),
        "exposed",
        "",
    )?;
    Ok(())
}

#[test]
fn a_preceding_edit_in_the_same_hunk_is_not_part_of_the_body() -> Result<()> {
    let prior = "def pick(n):\n    if n == 0:\n        return 'x'\n    return 'a'\n";
    let after = "def pick(n):\n    if n == 0:\n        return 'z'\n    if n <= 5:\n        return 'a'\n    return 'c'\n";
    check(prior, after, 4, BOUND, "weakly_exposed", "n == 6")?;
    check(&prior.replace("'a'", "'c'"), after, 4, BOUND, "exposed", "")?;
    let before = "def pick(n):\n    bonus = 0\n    y = 'a'\n    return y\n";
    let new =
        "def pick(n):\n    bonus = 1\n    y = 'c'\n    if n <= 5:\n        y = 'a'\n    return y\n";
    check(before, new, 4, BOUND, "weakly_exposed", "n == 6")
}

#[test]
fn the_entire_old_else_body_must_survive() -> Result<()> {
    let prior = "def pick(n):\n    if n == 0:\n        return 'z'\n";
    let old = format!("{prior}    else:\n        result = 'a'\n        return result\n");
    let new = format!(
        "{prior}    elif n <= 5:\n        result = 'a'\n        return result\n    return 'c'\n"
    );
    check(&old, &new, 4, BOUND, "weakly_exposed", "n == 6")?;
    let add = "result += 'b'\n        return result";
    for changed in ["return result + 'b'", add] {
        check(
            &old.replace("return result", changed),
            &new,
            4,
            BOUND,
            "exposed",
            "",
        )?;
    }
    check(
        &old,
        &new.replace("return result", add),
        4,
        "assert pick(5) == 'ab'",
        "exposed",
        "",
    )
}

#[test]
fn an_unread_route_cannot_supply_a_concrete_input() -> Result<()> {
    for (test, asked) in [("n > 5", ""), ("n == 6", "n == 7")] {
        let start = format!(
            "from math import isclose as skip\n\ndef pick(n):\n    if {test} and skip(n, 6):\n        return 'a'\n"
        );
        let prior = format!("{start}    return 'a'\n");
        let after = format!("{start}    if n <= 5:\n        return 'a'\n    return 'c'\n");
        check(&prior, &after, 6, BOUND, "weakly_exposed", asked)?;
    }
    Ok(())
}

#[test]
fn the_request_can_use_a_later_call_that_reaches_the_guard() -> Result<()> {
    let start = "def pick(n, skip):\n    if skip:\n        return 'z'\n";
    let prior = format!("{start}    return 'a'\n");
    let after = format!("{start}    if n <= 5:\n        return 'a'\n    return 'c'\n");
    let early = "assert pick(4, True) == 'z'";
    let inside = "assert pick(4, False) == 'a'";
    for calls in [format!("{early}\n{inside}"), format!("{inside}\n{early}")] {
        check(
            &prior,
            &after,
            4,
            &calls,
            "weakly_exposed",
            "n == 5 and 6, one assertion each",
        )?;
    }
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
        let repo = repository(OLD, NEW, &pytest(start))?;
        let root = repo.path();
        let found = header(root, 2)?;
        let id = found["canonical_gap_id"].as_str().ok_or("missing gap ID")?;
        assert_eq!(
            found["activation"]["missing_discriminators"][0]["value"],
            "n == 5 and 6, one assertion each"
        );
        // One isolated repository and one open attempt per continuation.
        let path = root.to_str().ok_or("non-UTF-8 fixture path")?;
        let cli = |args: &[&str]| {
            run(std::iter::once("ripr")
                .chain(args.iter().copied())
                .chain(["--root", path])
                .map(str::to_owned)
                .collect())
        };
        cli(&[
            "agent", "repair", "--gap-id", id, "--base", "HEAD~1", "--phase", "before",
        ])
        .map_err(|err| err.to_string())?;
        fs::write(
            root.join("tests/test_pick.py"),
            pytest(&format!("{start}\n{added}")),
        )?;
        commit(root, "test")?;
        match (missing, cli(&["continue"])) {
            (None, Ok(())) => {}
            (Some(value), Err(CommandError::Decision(message))) => assert!(
                message.contains("still reads `weakly_exposed`")
                    && message.contains(&format!("to `{value}`")),
                "{message}"
            ),
            (expected, actual) => {
                return Err(format!("remaining {expected:?}, got {actual:?}").into());
            }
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
        "assert pick(5) == 'a'; assert pick(6)",
        "assert pick(5) == 'a'; unused = pick(6)",
        "assert pick(5) == 'a'; print(pick(6))",
        "assert (pick(5), pick(6))[0] == 'a'",
        "assert [pick(6), pick(5)][-1] == 'a'",
        "assert pick(5) == 'a'\nassert pick(4) == 'a'",
    ] {
        check(OLD, NEW, 2, body, "weakly_exposed", "n == 6")?;
    }
    check(OLD, NEW, 2, &format!("{BOUND}; {GT}"), "exposed", "")?;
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
fn only_the_compared_unittest_arguments_supply_inputs() -> Result<()> {
    for (args, expected) in [
        ("pick(5), 'a', pick(6)", "weakly_exposed"),
        ("pick(5), 'a', msg=pick(6)", "weakly_exposed"),
        ("(pick(5), pick(6)), ('a', 'c')", "exposed"),
    ] {
        let body = format!(
            "from pick import pick\nfrom unittest import TestCase\n\nclass TestPick(TestCase):\n    def test_call(self):\n        self.assertEqual({args})\n"
        );
        let repo = repository(OLD, NEW, &body)?;
        let found = header(repo.path(), 2)?;
        assert_eq!(found["classification"], expected, "{args}");
        if expected == "weakly_exposed" {
            assert_eq!(
                found["activation"]["missing_discriminators"][0]["value"], "n == 6",
                "{args}"
            );
        }
    }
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

#[test]
fn an_alias_or_a_nested_block_cannot_lend_a_discarded_call_an_assertion() -> Result<()> {
    for (import, call) in [
        ("from pick import pick as choose", "choose"),
        ("import pick as lib", "lib.pick"),
    ] {
        for (prefix, suffix, expected) in [
            ("", "", "weakly_exposed"),
            ("assert ", " == 'c'", "exposed"),
        ] {
            let test = format!(
                "{import}\n\ndef test_pick():\n    assert {call}(5) == 'a'; {prefix}{call}(6){suffix}\n"
            );
            let repo = repository(OLD, NEW, &test)?;
            let found = header(repo.path(), 2)?;
            assert_eq!(found["classification"], expected, "{test}");
            if expected == "weakly_exposed" {
                assert_eq!(
                    found["missing_discriminators"][0]["value"], "n == 6",
                    "{test}"
                );
            }
        }
    }
    for split in ["", "\ndef test_other():\n"] {
        for (call, expected) in [("pick(6)", "weakly_exposed"), (GT, "exposed")] {
            let test = format!(
                "from pick import pick\nfrom contextlib import nullcontext\n\ndef test_pick():\n    {BOUND}\n{split}    with nullcontext():\n        {call}\n    assert 1 + 1 == 2\n"
            );
            let repo = repository(OLD, NEW, &test)?;
            let found = header(repo.path(), 2)?;
            assert_eq!(found["classification"], expected, "{test}");
            if expected == "weakly_exposed" {
                assert_eq!(
                    found["missing_discriminators"][0]["value"], "n == 6",
                    "{test}"
                );
            }
        }
    }
    check(
        OLD,
        NEW,
        2,
        &format!("answer = pick(6)\n{BOUND}\nassert answer == 'c'"),
        "exposed",
        "",
    )?;
    Ok(())
}

#[test]
fn a_truthiness_check_with_an_exact_companion_withholds_only_the_duplicate_request() -> Result<()> {
    let new = NEW.replace("'c'", "''");
    for (weak, strong, split) in [
        (
            "assert pick(5)",
            "assert pick(6) == ''",
            "\ndef test_other():\n",
        ),
        ("assert not pick(6)", BOUND, "\ndef test_other():\n"),
        ("assert pick(5)", "assert pick(6) == ''", ""),
    ] {
        let test = format!("{}{split}    {strong}\n", pytest(weak));
        let repo = repository(OLD, &new, &test)?;
        let found = header(repo.path(), 2)?;
        assert_eq!(found["classification"], "weakly_exposed", "{test}");
        assert_eq!(
            found["missing_discriminators"],
            serde_json::json!([]),
            "{test}"
        );
        let advice = found["missing"][0].as_str().ok_or("missing advice")?;
        assert!(
            advice.contains("test_pick") && advice.contains(weak),
            "{advice}"
        );
        assert_eq!(found["recommended_next_step"], "", "{test}");
    }
    check(
        OLD,
        &new,
        2,
        "assert pick(4)\nassert pick(6) == ''",
        "weakly_exposed",
        "n == 5",
    )?;
    check(
        OLD,
        &new,
        2,
        "assert pick(5) == 'a'\nassert pick(6) == ''",
        "exposed",
        "",
    )?;
    Ok(())
}

#[test]
fn a_forwarded_exact_companion_changes_only_advice_for_an_observed_pair() -> Result<()> {
    let new = NEW.replace("'c'", "''");
    let weak = "assert pick(5)";
    for (direct, other, argument, paired) in [
        (weak, "assert run(6) == ''", "amount", true),
        ("assert not pick(6)", "assert run(5) == 'a'", "amount", true),
        (weak, "run(6)\n    assert run(4) == 'a'", "amount", false),
        (weak, "assert run(4) == 'a'", "amount", false),
        (weak, "assert run(6) == 'a'", "4", false),
    ] {
        let app =
            format!("from pick import pick\n\n\ndef run(amount):\n    return pick({argument})\n");
        let test = format!("from app import run\n\n\ndef test_run():\n    {other}\n");
        let repo = with_files(
            OLD,
            &new,
            &pytest(direct),
            &[("app.py", &app), ("tests/test_app.py", &test)],
        )?;
        let found = header(repo.path(), 2)?;
        assert_eq!(found["classification"], "weakly_exposed", "{test}");
        let inputs = found["missing_discriminators"]
            .as_array()
            .ok_or("missing inputs")?;
        assert_eq!(inputs.is_empty(), paired, "{test}");
        if paired {
            let advice = found["missing"][0].as_str().ok_or("missing advice")?;
            assert!(
                advice.contains("test_pick") && advice.contains(direct),
                "{advice}"
            );
            assert_eq!(found["recommended_next_step"], "", "{test}");
        }
    }
    Ok(())
}
