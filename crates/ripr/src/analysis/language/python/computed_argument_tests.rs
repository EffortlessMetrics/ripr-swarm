//! #17881: an owner-call argument computed from integers the test spells out
//! places the input like the literal it evaluates to, and every shape the
//! reader does not fold stays exactly as unread as before.

use super::computed_argument::computed_integer_argument;
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_NEW: &str =
    "def clamp(n):\n    if n <= -1:\n        return \"low\"\n    return \"ok\"\n";
const OLD_LINE: &str = "    if n < -1:";
const NEW_LINE: &str = "    if n <= -1:";

fn class_with_test(test_source: &str) -> Result<ExposureClass, String> {
    let owners = extract_owners(Path::new("src/limits.py"), OWNER_NEW);
    let tests = extract_tests(Path::new("tests/test_limits.py"), test_source);
    classify_change_with_old(
        Path::new("src/limits.py"),
        2,
        NEW_LINE,
        Some(OLD_LINE),
        &owners,
        &tests,
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "expected a finding".to_string())
}

/// One test whose only owner call is the one in `statements`.
fn only(statements: &str) -> String {
    format!("from src.limits import clamp\n\n\ndef test_edge():\n{statements}\n")
}

/// The folded value of the first `clamp(...)` argument in `statements`.
fn folded(statements: &str) -> Result<Option<String>, String> {
    let source = only(statements);
    let tests = extract_tests(Path::new("tests/test_limits.py"), &source);
    let test = tests.first().ok_or("expected one test")?;
    let open = test
        .body_text
        .find("clamp(")
        .ok_or("expected an owner call")?
        + "clamp(".len();
    let close = test.body_text[open..]
        .find(") ==")
        .ok_or("expected a compared call")?;
    Ok(computed_integer_argument(
        test,
        &test.body_text[open..open + close],
        Some(open),
    ))
}

#[test]
fn a_computed_integer_argument_folds_to_its_value() -> Result<(), String> {
    for (statements, value) in [
        ("    x = 3\n    assert clamp(x + 2) == \"ok\"", "5"),
        ("    x = 1\n    assert clamp(x - 2) == \"low\"", "-1"),
        ("    assert clamp(- -1) == \"ok\"", "1"),
        ("    assert clamp(+5) == \"ok\"", "5"),
        ("    assert clamp(2 * (3 - 4)) == \"low\"", "-2"),
        (
            "    x = 4\n    y = -2\n    assert clamp(x * y + 1_000) == \"ok\"",
            "992",
        ),
    ] {
        assert_eq!(folded(statements)?.as_deref(), Some(value), "{statements}");
    }
    Ok(())
}

#[test]
fn every_other_argument_shape_stays_unread() -> Result<(), String> {
    for statements in [
        // A plain literal and a bare name belong to the existing readers.
        "    assert clamp(5) == \"ok\"",
        "    x = 5\n    assert clamp(x) == \"ok\"",
        // Not integer arithmetic the reader folds.
        "    assert clamp(3 + 2.0) == \"ok\"",
        "    assert clamp(10 / 2) == \"ok\"",
        "    assert clamp(10 // 2) == \"ok\"",
        "    assert clamp(2 ** 3) == \"ok\"",
        "    assert clamp(7 % 4) == \"ok\"",
        "    assert clamp(~1) == \"ok\"",
        "    assert clamp(True + 1) == \"ok\"",
        "    assert clamp(abs(-1)) == \"ok\"",
        "    assert clamp(len(\"ab\") + 1) == \"ok\"",
        // A name the test does not bind once, to an integer literal, before
        // the call.
        "    assert clamp(x + 2) == \"ok\"",
        "    x = 3\n    x = 4\n    assert clamp(x + 2) == \"ok\"",
        "    if True:\n        x = 3\n    assert clamp(x + 2) == \"ok\"",
        "    assert clamp(x + 2) == \"ok\"\n    x = 3",
        "    x = 3.5\n    assert clamp(x + 2) == \"ok\"",
        "    x = \"3\"\n    assert clamp(x * 2) == \"ok\"",
        "    x = True\n    assert clamp(x + 2) == \"ok\"",
        // Past the evaluator's integer width.
        "    assert clamp(170141183460469231731687303715884105727 + 1) == \"ok\"",
        "    assert clamp(170141183460469231731687303715884105727 * 2) == \"ok\"",
    ] {
        assert_eq!(folded(statements)?, None, "{statements}");
    }
    Ok(())
}

#[test]
fn a_computed_input_away_from_the_boundary_does_not_credit() -> Result<(), String> {
    // `clamp(5)`, `clamp(1)`: `n < -1` and `n <= -1` agree, the test passes
    // on both versions.
    for statements in [
        "    x = 3\n    assert clamp(x + 2) == \"ok\"",
        "    assert clamp(- -1) == \"ok\"",
        "    assert clamp(2 * 3) == \"ok\"",
    ] {
        assert_eq!(
            class_with_test(&only(statements))?,
            ExposureClass::WeaklyExposed,
            "{statements}"
        );
    }
    // The literal twins this matches.
    assert_eq!(
        class_with_test(&only("    assert clamp(5) == \"ok\""))?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_computed_input_on_the_boundary_keeps_its_credit() -> Result<(), String> {
    // `clamp(-1)` is `"ok"` before the edit and `"low"` after it.
    for statements in [
        "    x = 1\n    assert clamp(x - 2) == \"ok\"",
        "    assert clamp(1 - 2) == \"ok\"",
        "    assert clamp(-(3 - 2)) == \"ok\"",
    ] {
        assert_eq!(
            class_with_test(&only(statements))?,
            ExposureClass::Exposed,
            "{statements}"
        );
    }
    assert_eq!(
        class_with_test(&only("    assert clamp(-1) == \"ok\""))?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn an_unfolded_computed_argument_reads_as_it_did_before() -> Result<(), String> {
    // With no other strong call binding an input, the boundary rule does not
    // engage and the oracle verdict stands; these are the shapes the reader
    // leaves open (#17881 item 3, `abs` and other calls).
    for statements in [
        "    assert clamp(abs(-1)) == \"ok\"",
        "    assert clamp(10 // 2) == \"ok\"",
        "    assert clamp(3 + 2.0) == \"ok\"",
    ] {
        assert_eq!(
            class_with_test(&only(statements))?,
            ExposureClass::Exposed,
            "{statements}"
        );
    }
    Ok(())
}
