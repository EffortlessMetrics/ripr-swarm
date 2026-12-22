#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for early exits that precede an enclosing block (#17965).
//!
//! `if n >= 90: return "A"` above `if n >= 50: return "C"` keeps every input
//! of 90 or more away from the second arm. Each shape has a row that must stop
//! crediting `exposed` and controls that must keep it.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_FILE: &str = "src/m.py";
const TEST_FILE: &str = "tests/test_m.py";

/// Classify the line of `owner` that holds `"D"` (the edit of `"C"`) against
/// a test whose body is `assertions`.
fn classify(owner: &str, assertions: &str) -> Result<ExposureClass, String> {
    let index = owner
        .lines()
        .position(|line| line.contains("\"D\""))
        .ok_or("owner has the edited line")?;
    let new_line = owner.lines().nth(index).ok_or("line")?;
    let old_line = new_line.replace("\"D\"", "\"C\"");
    let test = format!("from src.m import grade\n\n\ndef test_grade():\n    {assertions}\n");
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let tests = extract_tests(Path::new(TEST_FILE), &test);
    classify_change_with_context(
        Path::new(OWNER_FILE),
        index + 1,
        new_line,
        Some(&old_line),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

const GRADE: &str = "def grade(n):\n    if n >= 90:\n        return \"A\"\n    if n >= 50:\n        return \"D\"\n    return \"F\"\n";

#[test]
fn an_arm_behind_an_exit_every_input_takes_does_not_credit() -> Result<(), String> {
    for assertions in [
        "assert grade(95) == \"A\"",
        "assert grade(90) == \"A\"",
        "assert grade(95) == \"A\"\n    assert grade(99) == \"A\"",
    ] {
        assert_eq!(
            classify(GRADE, assertions)?,
            ExposureClass::WeaklyExposed,
            "{assertions}"
        );
    }
    Ok(())
}

#[test]
fn an_input_that_passes_the_exit_and_enters_the_arm_keeps_credit() -> Result<(), String> {
    for assertions in [
        "assert grade(60) == \"C\"",
        "assert grade(89) == \"C\"",
        "assert grade(95) == \"A\"\n    assert grade(60) == \"C\"",
        "assert grade(compute()) == \"C\"",
    ] {
        assert_eq!(
            classify(GRADE, assertions)?,
            ExposureClass::Exposed,
            "{assertions}"
        );
    }
    Ok(())
}

#[test]
fn an_exit_two_levels_out_is_read() -> Result<(), String> {
    let owner = "def grade(n, bonus):\n    if n >= 90:\n        return \"A\"\n    if bonus:\n        if n >= 50:\n            return \"D\"\n    return \"F\"\n";
    assert_eq!(
        classify(owner, "assert grade(95, True) == \"A\"")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify(owner, "assert grade(60, True) == \"C\"")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn an_exit_before_a_loop_or_try_that_holds_the_edit_is_read() -> Result<(), String> {
    for owner in [
        "def grade(n, items=(1,)):\n    if n >= 90:\n        return \"A\"\n    for item in items:\n        if item:\n            return \"D\"\n    return \"F\"\n",
        "def grade(n):\n    if n >= 90:\n        return \"A\"\n    try:\n        if n >= 50:\n            return \"D\"\n    finally:\n        pass\n    return \"F\"\n",
    ] {
        assert_eq!(
            classify(owner, "assert grade(95) == \"A\"")?,
            ExposureClass::WeaklyExposed,
            "{owner}"
        );
        assert_eq!(
            classify(owner, "assert grade(60) == \"C\"")?,
            ExposureClass::Exposed,
            "{owner}"
        );
    }
    Ok(())
}

#[test]
fn an_exit_that_does_not_always_leave_keeps_credit() -> Result<(), String> {
    for owner in [
        // The `return` sits under an inner `if`.
        "def grade(n, strict=False):\n    if n >= 90:\n        if strict:\n            return \"A\"\n    if n >= 50:\n        return \"D\"\n    return \"F\"\n",
        // The arm rebinds the parameter and falls through.
        "def grade(n):\n    if n >= 90:\n        n = 60\n    if n >= 50:\n        return \"D\"\n    return \"F\"\n",
        // A `raise` inside a `try` is caught, and the owner carries on.
        "def grade(n):\n    try:\n        if n >= 90:\n            raise ValueError\n    except ValueError:\n        pass\n    if n >= 50:\n        return \"D\"\n    return \"F\"\n",
        // The loop rebinds the parameter the exit reads.
        "def grade(n):\n    for n in [60]:\n        if n >= 90:\n            return \"A\"\n        if n >= 50:\n            return \"D\"\n    return \"F\"\n",
    ] {
        assert_eq!(
            classify(owner, "assert grade(95) == \"C\"")?,
            ExposureClass::Exposed,
            "{owner}"
        );
    }
    Ok(())
}

#[test]
fn an_exit_inside_the_handler_of_the_raising_try_keeps_credit() -> Result<(), String> {
    // `grade(95)` raises, is caught, and takes the handler's `n >= 50` arm.
    let owner = "def grade(n):\n    try:\n        if n >= 90:\n            raise ValueError\n        grade_text = \"F\"\n    except ValueError:\n        if n >= 50:\n            return \"D\"\n        grade_text = \"A\"\n    return grade_text\n";
    assert_eq!(
        classify(owner, "assert grade(95) == \"C\"")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_trailing_comment_on_the_exit_header_is_not_part_of_the_condition() -> Result<(), String> {
    let owner = "def grade(n):\n    if n >= 90:  # top grade\n        return \"A\"\n    if n >= 50:\n        return \"D\"\n    return \"F\"\n";
    assert_eq!(
        classify(owner, "assert grade(95) == \"A\"")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify(owner, "assert grade(60) == \"C\"")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_match_capture_of_the_compared_parameter_keeps_credit() -> Result<(), String> {
    // `case (True, n):` rebinds `n` to 60, so the call's 95 no longer
    // predicts what the `n >= 90` exit reads.
    let owner = "def grade(n, override, score):\n    match (override, score):\n        case (True, n):\n            pass\n    if n >= 90:\n        return \"A\"\n    if n >= 50:\n        return \"D\"\n    return \"F\"\n";
    assert_eq!(
        classify(owner, "assert grade(95, True, 60) == \"C\"")?,
        ExposureClass::Exposed
    );
    Ok(())
}
