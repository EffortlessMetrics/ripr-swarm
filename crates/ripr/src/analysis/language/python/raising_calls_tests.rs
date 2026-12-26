#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for calls that raise before the changed line (#21846).
//!
//! Each shape has a row whose edit no test notices, which must read
//! `weakly_exposed`, and a twin whose tests fail on a broken line, which must
//! keep `exposed`. Both were checked with pytest on the broken line.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use super::raising_calls::ordering_raises;
use super::*;
use std::path::Path;

/// Classify the line of `owner` that holds `7` (the edit of `6`) against the
/// indented test `body`.
fn classify(owner: &str, body: &str) -> Result<ExposureClass, String> {
    let index = owner
        .lines()
        .position(|line| line.contains('7'))
        .ok_or("owner has the edited line")?;
    let new_line = owner.lines().nth(index).ok_or("line")?;
    let test = format!("import pytest\nfrom src.m import size_of\n\n\ndef test_f():\n{body}");
    let owners = extract_owners(Path::new("src/m.py"), owner);
    let tests = extract_tests(Path::new("tests/test_m.py"), &test);
    classify_change_with_context(
        Path::new("src/m.py"),
        index + 1,
        new_line,
        Some(&new_line.replace('7', "6")),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

fn assert_class(owner: &str, body: &str, class: ExposureClass) -> Result<(), String> {
    assert_eq!(classify(owner, body)?, class, "{owner}\n{body}");
    Ok(())
}

const GUARDED: &str =
    "def size_of(size, top):\n    if size > top:\n        return 7\n    return size\n";
const CONVERTS: &str = "def size_of(text, strict=False):\n    size = int(text)\n    if strict:\n        return 7\n    return size\n";

#[test]
fn a_call_whose_guard_comparison_raises_does_not_run_the_arm() -> Result<(), String> {
    for raising in [
        "    with pytest.raises(TypeError):\n        size_of('a', 5)\n",
        "    with pytest.raises(TypeError):\n        size_of(None, 5)\n",
        "    with pytest.raises(TypeError):\n        size_of(4, None)\n",
        "    pytest.raises(TypeError, size_of, 'a', 5)\n",
    ] {
        let body = format!("{raising}    assert size_of(4, 5) == 4\n");
        assert_class(GUARDED, &body, ExposureClass::WeaklyExposed)?;
        let body = format!("{body}    assert size_of(9, 5) == 7\n");
        assert_class(GUARDED, &body, ExposureClass::Exposed)?;
    }
    Ok(())
}

#[test]
fn a_changed_line_that_can_raise_is_still_behind_a_raising_guard() -> Result<(), String> {
    let owner = GUARDED.replace("return 7", "return top + 7");
    let raises = "    with pytest.raises(TypeError):\n        size_of('a', 5)\n";
    assert_class(
        &owner,
        &format!("{raises}    assert size_of(4, 5) == 4\n"),
        ExposureClass::WeaklyExposed,
    )?;
    assert_class(
        &owner,
        &format!("{raises}    assert size_of(9, 5) == 12\n"),
        ExposureClass::Exposed,
    )
}

#[test]
fn a_call_that_raises_at_an_exit_or_chain_does_not_run_the_line_below() -> Result<(), String> {
    let raises = "    with pytest.raises(TypeError):\n        size_of('a')\n";
    for owner in [
        "def size_of(size):\n    if size > 3:\n        return 1\n    return 7\n",
        "def size_of(size):\n    if size > 3:\n        return 1\n    else:\n        return 7\n",
    ] {
        assert_class(
            owner,
            &format!("{raises}    assert size_of(9) == 1\n"),
            ExposureClass::WeaklyExposed,
        )?;
        assert_class(
            owner,
            &format!("{raises}    assert size_of(9) == 1\n    assert size_of(2) == 7\n"),
            ExposureClass::Exposed,
        )?;
    }
    Ok(())
}

#[test]
fn an_exit_whose_first_operand_is_false_raises_nothing() -> Result<(), String> {
    let owner =
        "def size_of(size, flag):\n    if flag and size > 3:\n        return 1\n    return 7\n";
    assert_class(
        owner,
        "    assert size_of('a', False) == 7\n    assert size_of(9, True) == 1\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn a_call_expected_to_raise_did_not_run_a_plain_return() -> Result<(), String> {
    let raises = "    with pytest.raises(ValueError):\n        size_of('bad', strict=True)\n";
    for returned in ["7", "-7", "(7, strict)"] {
        let owner = CONVERTS.replace("return 7", &format!("return {returned}"));
        assert_class(
            &owner,
            &format!("{raises}    assert size_of('3') == 3\n"),
            ExposureClass::WeaklyExposed,
        )?;
        assert_class(
            &owner,
            &format!(
                "{raises}    assert size_of('3') == 3\n    assert size_of('3', True) == {returned}\n"
            ),
            ExposureClass::Exposed,
        )?;
    }
    Ok(())
}

/// The call ran the changed `return` and something else raised, so the test
/// may see the edit and the finding keeps its credit.
#[test]
fn a_raise_that_may_follow_the_changed_return_keeps_credit() -> Result<(), String> {
    let value = "    assert size_of('3') == 3\n";
    for block in [
        "        size_of('3', strict=True).upper()\n",
        "        size = size_of('3', strict=True)\n        size.upper()\n",
        "        str.upper(size_of('3', strict=True))\n",
    ] {
        let body = format!("    with pytest.raises((AttributeError, TypeError)):\n{block}{value}");
        assert_class(CONVERTS, &body, ExposureClass::Exposed)?;
    }
    let raises = "    with pytest.raises(TypeError):\n        size_of('3', strict=True)\n";
    let raising_return = CONVERTS.replace("return 7", "return size[7]");
    assert_class(
        &raising_return,
        &format!("{raises}{value}"),
        ExposureClass::Exposed,
    )?;
    let swallowed = "    try:\n        with pytest.raises(ValueError):\n            size_of('3', strict=True)\n    except BaseException:\n        pass\n";
    assert_class(
        CONVERTS,
        &format!("{swallowed}{value}"),
        ExposureClass::Exposed,
    )
}

/// The call raised on the changed line itself, ahead of its `return`.
#[test]
fn a_return_that_shares_its_line_keeps_credit() -> Result<(), String> {
    for line in [
        "if text[7]: return 1",
        "text = int(text) + 7; return text",
        "int(text); return 7",
    ] {
        let owner = format!(
            "def size_of(text, strict=False):\n    if strict:\n        {line}\n    return text\n"
        );
        assert_class(
            &owner,
            "    with pytest.raises((IndexError, ValueError)):\n        size_of('bad', True)\n    assert size_of('3') == '3'\n",
            ExposureClass::Exposed,
        )?;
    }
    Ok(())
}

/// Without a `raises` block nothing shows that the call raised: a wrapper of
/// the same name may convert `'9'` first.
#[test]
fn an_unorderable_argument_that_is_not_expected_to_raise_keeps_credit() -> Result<(), String> {
    assert_class(
        GUARDED,
        "    assert size_of('9', 5) == 7\n    assert size_of(4, 5) == 4\n",
        ExposureClass::Exposed,
    )?;
    // Not pytest's `raises`: the file does not import it.
    assert_class(
        GUARDED,
        "    with raises(TypeError):\n        size_of('a', 5)\n    assert size_of(4, 5) == 4\n",
        ExposureClass::Exposed,
    )
}

#[test]
fn only_mixed_kinds_raise_when_ordered() {
    for (left, right) in [("'a'", "5"), ("5", "'a'"), ("None", "5"), ("None", "None")] {
        assert!(ordering_raises(left, ">", right), "{left} > {right}");
        assert!(!ordering_raises(left, "==", right), "{left} == {right}");
    }
    for (left, right) in [("True", "5"), ("1.5", "5"), ("'a'", "'b'"), ("limit", "5")] {
        assert!(!ordering_raises(left, "<=", right), "{left} <= {right}");
    }
}
