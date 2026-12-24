#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for `not` over a comparison or a parenthesized condition, and for a
//! parenthesized operand, in a guard (#17965; RIPR-SPEC-0260, "Understood
//! guard forms"): `if not (a is None):` and `if not a > 5:` are read from the
//! values each call binds, and an operand the reader cannot evaluate keeps
//! the row its credit.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_FILE: &str = "src/grade.py";
const TEST_FILE: &str = "tests/test_grade.py";

/// Classify the `return "C"` line under `if {guard}:` against a test
/// asserting `{call} == {expected}`.
fn classify(guard: &str, call: &str, expected: &str) -> Result<ExposureClass, String> {
    let owner =
        format!("def grade(a, b):\n    if {guard}:\n        return \"C\"\n    return \"F\"\n");
    let owners = extract_owners(Path::new(OWNER_FILE), &owner);
    let tests = extract_tests(
        Path::new(TEST_FILE),
        &format!(
            "from src.grade import grade\n\n\ndef test_grade():\n    assert {call} == {expected}\n"
        ),
    );
    classify_change_with_context(
        Path::new(OWNER_FILE),
        3,
        "        return \"C\"",
        Some("        return \"D\""),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(&owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

#[test]
fn a_negated_condition_no_input_satisfies_does_not_credit() -> Result<(), String> {
    for (guard, call) in [
        ("not (a is None)", "grade(None, 1)"),
        ("not (a > 5)", "grade(9, 1)"),
        ("not a > 5", "grade(9, 1)"),
        ("not (a in (1, 2))", "grade(1, 1)"),
        ("not (a > 5 or b > 5)", "grade(9, 1)"),
        ("not (a > 5 or b > 5)", "grade(1, 9)"),
        ("not (a > 5 and b > 5)", "grade(9, 9)"),
        ("not not a", "grade(0, 1)"),
        ("not (not a)", "grade(0, 1)"),
        ("not ((a > 5))", "grade(9, 1)"),
        // Beside other operands.
        ("not (a > 5) and b > 0", "grade(9, 1)"),
        ("b > 0 and not a > 5", "grade(9, 1)"),
        ("not (a > 5) or b > 5", "grade(9, 1)"),
        // A grouped `or` as one operand of an `and`.
        ("(a > 5 or b > 5) and a > 0", "grade(1, 1)"),
        ("a > 0 and (a > 5 or b > 5)", "grade(1, 1)"),
    ] {
        assert_eq!(
            classify(guard, call, "\"F\"")?,
            ExposureClass::WeaklyExposed,
            "{guard} with {call}"
        );
    }
    Ok(())
}

#[test]
fn an_input_that_satisfies_the_negated_condition_keeps_credit() -> Result<(), String> {
    for (guard, call) in [
        ("not (a is None)", "grade(3, 1)"),
        ("not (a > 5)", "grade(1, 1)"),
        ("not a > 5", "grade(5, 1)"),
        ("not (a > 5 or b > 5)", "grade(1, 1)"),
        ("not (a > 5 and b > 5)", "grade(9, 1)"),
        ("not not a", "grade(2, 1)"),
        ("not (a > 5) or b > 5", "grade(9, 9)"),
        ("(a > 5 or b > 5) and a > 0", "grade(1, 9)"),
    ] {
        assert_eq!(
            classify(guard, call, "\"C\"")?,
            ExposureClass::Exposed,
            "{guard} with {call}"
        );
    }
    Ok(())
}

#[test]
fn an_operand_the_reader_cannot_evaluate_keeps_credit() -> Result<(), String> {
    for (guard, call) in [
        // A name with no readable value, and an argument that is not a literal.
        ("not (a > LIMIT)", "grade(9, 1)"),
        ("not (a > 5)", "grade(int(\"9\"), 1)"),
        // A call inside the group may change what another operand reads.
        ("not (check(a))", "grade(9, 1)"),
        ("not (a > 5 or check(b))", "grade(9, 1)"),
        // A tuple, a conditional expression, a generator and a lambda are not
        // a grouped condition.
        ("not (a, b)", "grade(9, 1)"),
        ("not (a > 5 if b else a)", "grade(9, 1)"),
        ("not (x for x in a)", "grade(9, 1)"),
        ("not (lambda: a)", "grade(9, 1)"),
        // Two groups are not one group.
        ("not (a > 5) == (b > 5)", "grade(9, 9)"),
        // One unread disjunct inside the group leaves the group unread.
        ("not (a > LIMIT or b > 5)", "grade(9, 1)"),
    ] {
        assert_eq!(
            classify(guard, call, "\"F\"")?,
            ExposureClass::Exposed,
            "{guard} with {call}"
        );
    }
    Ok(())
}
