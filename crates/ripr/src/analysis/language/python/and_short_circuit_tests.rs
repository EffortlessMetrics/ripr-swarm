#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for an `and` guard that holds a call (#17965; RIPR-SPEC-0260,
//! "Understood guard forms"): an operand ahead of the first call or walrus
//! that is false for an input excludes that input, and nothing at or after
//! the call does (#14273).

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_FILE: &str = "src/grade.py";
const TEST_FILE: &str = "tests/test_grade.py";

/// An owner whose changed `return "C"` sits under `guard`.
fn owner(parameters: &str, guard: &str) -> String {
    format!("def grade({parameters}):\n    if {guard}:\n        return \"C\"\n    return \"F\"\n")
}

/// Classify the `return "C"` line of `owner` against a test asserting
/// `{call} == {expected}`.
fn classify(owner: &str, call: &str, expected: &str) -> Result<ExposureClass, String> {
    let (index, new_line) = owner
        .lines()
        .enumerate()
        .find(|(_, line)| line.trim() == "return \"C\"")
        .ok_or("owner has a `return \"C\"` line")?;
    let old_line = new_line.replace("\"C\"", "\"D\"");
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let tests = extract_tests(
        Path::new(TEST_FILE),
        &format!(
            "from src.grade import grade\n\n\ndef test_grade():\n    assert {call} == {expected}\n"
        ),
    );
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

#[test]
fn a_false_operand_ahead_of_the_call_does_not_credit() -> Result<(), String> {
    for (parameters, guard, call) in [
        ("a, b", "a > 0 and len(str(b)) > 0", "grade(-1, 1)"),
        ("a, b", "a > 0 and check(b)", "grade(0, 1)"),
        // The usual spelling: a `None` test ahead of a method call.
        ("text", "text is not None and text.strip()", "grade(None)"),
        ("text", "text and text.strip()", "grade(\"\")"),
        // Any operand ahead of the call counts, not only the first.
        ("a, b", "a > 0 and b > 0 and check(a)", "grade(1, -1)"),
        (
            "a, b",
            "a > 0 and b > 0 and check(a) and check(b)",
            "grade(-1, 1)",
        ),
        // A walrus ends the read the same way a call does.
        ("a, b", "a > 0 and (n := b) > 0", "grade(-1, 1)"),
    ] {
        assert_eq!(
            classify(&owner(parameters, guard), call, "\"F\"")?,
            ExposureClass::WeaklyExposed,
            "{guard} with {call}"
        );
    }
    // The same guard around a nested arm.
    let nested = "def grade(a, b, c):\n    if a > 0 and len(str(b)) > 0:\n        if c > 0:\n            return \"C\"\n    return \"F\"\n";
    assert_eq!(
        classify(nested, "grade(-1, 1, 1)", "\"F\"")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn an_input_that_passes_the_leading_operands_keeps_credit() -> Result<(), String> {
    for (parameters, guard, call) in [
        ("a, b", "a > 0 and len(str(b)) > 0", "grade(1, 1)"),
        ("text", "text is not None and text.strip()", "grade(\"x\")"),
        ("a, b", "a > 0 and b > 0 and check(a)", "grade(1, 1)"),
    ] {
        assert_eq!(
            classify(&owner(parameters, guard), call, "\"C\"")?,
            ExposureClass::Exposed,
            "{guard} with {call}"
        );
    }
    Ok(())
}

#[test]
fn an_operand_at_or_after_the_call_never_excludes() -> Result<(), String> {
    for (parameters, guard, call) in [
        // The call runs first and may change what `a` holds (#14273).
        ("a, b", "len(str(b)) > 0 and a > 0", "grade(-1, 1)"),
        ("a, b", "check(b) and a > 0", "grade(-1, 1)"),
        ("a, b", "(n := b) > 0 and a > 0", "grade(-1, 1)"),
        // A true operand, then the call, then a false one.
        ("a, b", "b > 0 and check(a) and a > 0", "grade(-1, 1)"),
        // The false operand shares its conjunct with a call.
        ("a, b", "a > check(b) and b > 0", "grade(-1, 1)"),
        // `or` gives a second way in, so the condition is refused whole.
        ("a, b", "a > 0 and check(b) or b > 0", "grade(-1, 1)"),
        ("a, b", "b < 0 or a > 0 and check(b)", "grade(-1, 1)"),
        // The leading operand is not readable for this input.
        ("a, b", "a > LIMIT and check(b)", "grade(-1, 1)"),
        ("a, b", "a > 0 and check(b)", "grade(int(\"-1\"), 1)"),
    ] {
        assert_eq!(
            classify(&owner(parameters, guard), call, "\"F\"")?,
            ExposureClass::Exposed,
            "{guard} with {call}"
        );
    }
    // A leading operand the function rebinds no longer holds the call value.
    let rebound = "def grade(a, b):\n    a = abs(a)\n    if a > 0 and check(b):\n        return \"C\"\n    return \"F\"\n";
    assert_eq!(
        classify(rebound, "grade(-1, 1)", "\"F\"")?,
        ExposureClass::Exposed
    );
    Ok(())
}
