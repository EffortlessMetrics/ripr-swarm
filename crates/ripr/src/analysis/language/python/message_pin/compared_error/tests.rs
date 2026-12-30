#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! The rows were compared with real `pytest` runs of both versions: a gap
//! passes on both.

use super::super::super::assertion_selection::PythonAssertionFocus;
use super::super::super::owners_tests::{extract_owners, extract_tests};
use super::super::super::probe_shape::classify_probe_shape;
use super::super::super::related_tests::related_test_candidates;
use super::super::python_message_pin_gap;
use std::path::Path;

const OLD: &str = "        raise ValueError(\"bad\")";
const NEW: &str = "        raise ValueError(\"wrong\")";
const TEXT: &str = "assert str(error.value) == \"bad\"";

/// `first` is the message of the other `raise`.
fn is_gap(first: &str, test: &str) -> Result<bool, String> {
    gap_of(
        &format!(
            "def check(x):\n    if x > 9:\n        raise ValueError({first})\n    if x < 0:\n{NEW}\n    return x\n"
        ),
        test,
    )
}

fn gap_of(source: &str, test: &str) -> Result<bool, String> {
    let owner = extract_owners(Path::new("subject.py"), source)
        .into_iter()
        .find(|owner| owner.name == "check")
        .ok_or("no owner")?;
    let line = 1 + source
        .lines()
        .position(|line| line == NEW)
        .ok_or("no changed line")?;
    let focus = PythonAssertionFocus::for_change(classify_probe_shape(NEW).0, NEW, Some(OLD));
    let test = format!("import pytest\n\nfrom subject import check\n\n\n{test}");
    let tests = extract_tests(Path::new("tests/test_check.py"), &test);
    let candidates = related_test_candidates(&owner, &tests);
    if candidates.is_empty() {
        return Err(format!("no related test: {test}"));
    }
    let gap = python_message_pin_gap(
        NEW,
        Some(OLD),
        &owner,
        Some(source),
        line,
        &candidates,
        &focus,
    );
    Ok(gap.is_some())
}

fn caught(call: &str, after: &str) -> String {
    format!("    with pytest.raises(ValueError) as error:\n        {call}\n    {after}\n")
}

const PLAIN: &str = "    with pytest.raises(ValueError):\n        check(-1)\n";

#[test]
fn a_text_of_the_other_raise_is_a_gap() -> Result<(), String> {
    for (first, after) in [
        ("\"bad\"", TEXT),
        ("\"bad\"", "assert \"bad\" == str(error.value)"),
        ("\"bad\"", "assert error.value.args == (\"bad\",)"),
        ("\"bad\"", "assert error.value.args[0] == \"bad\""),
        ("\"too big\"", "assert str(error.value) == \"too big\""),
    ] {
        let test = format!("def test_check():\n{}{PLAIN}", caught("check(20)", after));
        assert!(is_gap(first, &test)?, "{test}");
    }
    Ok(())
}

#[test]
fn a_text_that_the_changed_raise_gives_keeps_the_credit() -> Result<(), String> {
    let both = format!("{}{}", caught("check(20)", TEXT), caught("check(-1)", TEXT));
    for test in [
        format!("def test_check():\n{}", caught("check(-1)", TEXT)),
        format!("def test_check():\n{both}"),
        // The value of `x` is not read.
        format!(
            "def test_check():\n    x = pick()\n{}",
            caught("check(x)", TEXT)
        ),
        // One row of the table gets to the changed `raise`.
        format!(
            "@pytest.mark.parametrize(\"x\", [20, -1])\ndef test_check(x):\n{}",
            caught("check(x)", TEXT)
        ),
        // A later line reads the error again.
        format!(
            "def test_check():\n{}    assert error.value.args[0].startswith(\"b\")\n",
            caught("check(20)", TEXT)
        ),
        // The text is not written in the assertion.
        format!(
            "def test_check():\n{}",
            caught("check(-1)", "assert str(error.value) == EXPECTED")
        ),
    ] {
        assert!(!is_gap("\"bad\"", &test)?, "{test}");
    }
    Ok(())
}

/// A later pattern that fits only the old message may reach the changed
/// `raise`. One in a block that is read to miss it says nothing.
#[test]
fn a_stale_pattern_beside_the_text() -> Result<(), String> {
    let pattern = |call: &str| {
        format!("    with pytest.raises(ValueError, match=\"bad\"):\n        {call}\n")
    };
    let text = format!("def test_check():\n{}", caught("check(20)", TEXT));
    assert!(!is_gap("\"bad\"", &(text.clone() + &pattern("check(-1)")))?);
    assert!(is_gap("\"bad\"", &(text + &pattern("check(20)") + PLAIN))?);
    Ok(())
}

/// Any other statement of the block may run the changed `raise`.
#[test]
fn a_block_with_another_call_keeps_the_credit() -> Result<(), String> {
    for call in ["check(1)\n        run(20)", "check(run(20))"] {
        let test = format!(
            "def run(x):\n    return check(-x)\n\n\ndef test_check():\n{}{PLAIN}",
            caught(call, TEXT)
        );
        assert!(!is_gap("\"bad\"", &test)?, "{test}");
    }
    Ok(())
}

/// The other `raise` stands in a function that `check` calls first.
#[test]
fn a_text_raised_by_a_called_function() -> Result<(), String> {
    let source = format!(
        "def big(x):\n    if x > 9:\n        raise ValueError(\"bad\")\n\n\ndef check(x):\n    big(x)\n    if x < 0:\n{NEW}\n    return x\n"
    );
    let other = format!("def test_check():\n{}{PLAIN}", caught("check(20)", TEXT));
    let changed = format!("def test_check():\n{}", caught("check(-1)", TEXT));
    assert!(gap_of(&source, &other)?);
    assert!(!gap_of(&source, &changed)?);
    Ok(())
}
