#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for closed integer arithmetic in a guard operand or a call argument
//! (#17965; RIPR-SPEC-0260, "Understood guard forms"): `size < 1024**3` and a
//! row `1024 * 1024` read as the values they compute, and nothing that could
//! compute another value is read.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::integer_expression::{fold_comparison_operands, folded_integer};
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_FILE: &str = "src/stats.py";
const TEST_FILE: &str = "tests/test_stats.py";

/// An owner whose changed `return 11` sits in the `else` of a two-guard
/// chain, so only an input at or above `{high}` runs it.
fn chain(low: &str, high: &str) -> String {
    format!(
        "def size_code(size):\n    if size < {low}:\n        return 1\n    elif size < {high}:\n        return 2\n    else:\n        return 11\n"
    )
}

/// Classify the `return 11` line of `owner` against a test asserting
/// `size_code({argument}) == {expected}`.
fn classify(owner: &str, argument: &str, expected: &str) -> Result<ExposureClass, String> {
    let line = owner
        .lines()
        .position(|line| line.trim() == "return 11")
        .ok_or("owner has a `return 11` line")?
        + 1;
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let tests = extract_tests(
        Path::new(TEST_FILE),
        &format!(
            "from src.stats import size_code\n\n\ndef test_size_code():\n    assert size_code({argument}) == {expected}\n"
        ),
    );
    classify_change_with_context(
        Path::new(OWNER_FILE),
        line,
        "        return 11",
        Some("        return 10"),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

#[test]
fn closed_integer_expressions_fold_to_their_value() {
    for (text, value) in [
        ("1024**2", "1048576"),
        ("1024 ** 3", "1073741824"),
        ("1024 * 1024", "1048576"),
        ("60 * 60 * 24", "86400"),
        ("2 + 3 * 4", "14"),
        ("(2 + 3) * 4", "20"),
        ("10 - 2 - 3", "5"),
        ("-2**2", "-4"),
        ("(-2)**2", "4"),
        ("2**3**2", "512"),
        ("2 ** -0", "1"),
        ("1_000 * 1_000", "1000000"),
        ("+5", "5"),
        ("(7)", "7"),
        ("0 * 00", "0"),
    ] {
        assert_eq!(folded_integer(text).as_deref(), Some(value), "{text}");
    }
}

#[test]
fn anything_else_is_not_folded() {
    for text in [
        // A plain literal keeps its spelling for the literal readers.
        "1024",
        "-3",
        "1_000",
        // Names, calls, attributes, subscripts, strings.
        "KB * 1024",
        "1024 * size",
        "pow(2, 10)",
        "2 * limits.KB",
        "sizes[0] * 2",
        "'a' * 3",
        // Operators this reader does not model.
        "1024 / 2",
        "1024 // 2",
        "1024 % 3",
        "1 << 10",
        "6 & 3",
        "6 | 1",
        "6 ^ 1",
        "~5",
        "2 @ 3",
        // Not integers, or not Python integer literals.
        "1.5 * 2",
        "2e3 * 2",
        "0x10 * 2",
        "2j * 2",
        "010 * 2",
        "1__0 * 2",
        "1_ * 2",
        // A negative exponent makes a float; a huge value leaves the range.
        "2 ** -1",
        "10 ** 40",
        "2 ** 2 ** 2 ** 2 ** 2",
        // Tuples, unbalanced brackets, trailing text, nothing.
        "(1, 2)",
        "(2 * 3",
        "2 * 3)",
        "2 * 3 if x else 4",
        "2 *",
        "",
    ] {
        assert_eq!(folded_integer(text), None, "{text}");
    }
}

#[test]
fn deep_nesting_is_refused_rather_than_followed() {
    let deep = format!("{}1{} * 2", "(".repeat(40), ")".repeat(40));
    assert_eq!(folded_integer(&deep), None);
    let shallow = format!("{}1{} * 2", "(".repeat(4), ")".repeat(4));
    assert_eq!(folded_integer(&shallow).as_deref(), Some("2"));
}

#[test]
fn a_comparison_keeps_its_grouping_around_a_folded_operand() {
    let fold = |text: &str| {
        let start = text.find(['<', '>', '=', '!'])?;
        let len = if text[start + 1..].starts_with('=') {
            2
        } else {
            1
        };
        fold_comparison_operands(text, start, len)
    };
    assert_eq!(
        fold("size < 1024**2"),
        Some(("size < 1048576".to_string(), 5))
    );
    assert_eq!(
        fold("not (size < 1024 ** 3)"),
        Some(("not (size < 1073741824)".to_string(), 10))
    );
    assert_eq!(
        fold("60 * 60 >= seconds"),
        Some(("3600 >= seconds".to_string(), 5))
    );
    assert_eq!(
        fold("not (2 * 8 == width)"),
        Some(("not ( 16 == width)".to_string(), 9))
    );
    // Neither operand is a closed integer expression.
    assert_eq!(fold("size < 1024"), None);
    assert_eq!(fold("size < KB * 1024"), None);
    assert_eq!(fold("size * 2 < 1024"), None);
    assert_eq!(fold("size < limit - 1"), None);
}

#[test]
fn an_input_below_a_computed_bound_does_not_credit() -> Result<(), String> {
    // `size_code(5)` returns at the first guard; the `else` arm never runs.
    assert_eq!(
        classify(&chain("1024", "1024**2"), "5", "1")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify(&chain("2 * 512", "1024 * 1024"), "2000", "2")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_computed_argument_below_the_bound_does_not_credit() -> Result<(), String> {
    // `1024 * 512` is 524288, under the literal bound.
    assert_eq!(
        classify(&chain("1024", "1048576"), "1024 * 512", "2")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify(&chain("1024", "1024**2"), "2**10", "2")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn an_input_that_enters_the_arm_keeps_credit() -> Result<(), String> {
    for (owner, argument) in [
        (chain("1024", "1024**2"), "1048576"),
        (chain("1024", "1024**2"), "1024**2"),
        (chain("1024", "1048576"), "1024 * 1024"),
        (chain("1024", "1024**2"), "2 * 1024**2"),
    ] {
        assert_eq!(
            classify(&owner, argument, "11")?,
            ExposureClass::Exposed,
            "{argument}"
        );
    }
    Ok(())
}

#[test]
fn an_unreadable_bound_or_argument_keeps_credit() -> Result<(), String> {
    for (owner, argument, expected) in [
        // Division and shifts are not modelled. `2000` passes the first
        // guard, so only the unread second one could exclude it.
        (chain("1024", "8192 // 2"), "2000", "2"),
        (chain("1024", "1 << 20"), "2000", "2"),
        // A name in the bound.
        (
            format!("KB = 1024\n\n\n{}", chain("1024", "KB * 1024")),
            "2000",
            "2",
        ),
        // A computed argument this reader does not fold.
        (chain("1024", "1024**2"), "10 // 2", "1"),
        (chain("1024", "1024**2"), "int('5')", "1"),
    ] {
        assert_eq!(
            classify(&owner, argument, expected)?,
            ExposureClass::Exposed,
            "{argument} against\n{owner}"
        );
    }
    Ok(())
}

#[test]
fn a_literal_guard_ahead_of_an_unread_one_still_excludes_its_row() -> Result<(), String> {
    // `5` returns at `size < 1024`, whatever the unread second bound says.
    assert_eq!(
        classify(&chain("1024", "8192 // 2"), "5", "1")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

/// `prelude`, then the two-guard chain of [`chain`].
fn chain_under(prelude: &str, low: &str, high: &str) -> String {
    format!("{prelude}\n\n{}", chain(low, high))
}

#[test]
fn a_module_constant_bound_to_arithmetic_is_read_as_its_value() {
    let source =
        "KB = 1024\nMB = 1024**2\nGB: int = 1024 * 1024 * 1024\nHALF = 1024 // 2\nNAMED = KB * 2\n";
    let owners = extract_owners(
        Path::new(OWNER_FILE),
        &format!("{source}\n\ndef f(size):\n    return size\n"),
    );
    let constants: Vec<(&str, &str)> = owners
        .first()
        .map(|owner| {
            owner
                .module_constants
                .iter()
                .map(|constant| (constant.name.as_str(), constant.value.as_str()))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        constants,
        vec![("KB", "1024"), ("MB", "1048576"), ("GB", "1073741824")]
    );
}

#[test]
fn an_input_below_an_arithmetic_module_constant_does_not_credit() -> Result<(), String> {
    let owner = chain_under("KB = 1024\nMB = 1024**2", "KB", "MB");
    assert_eq!(classify(&owner, "5", "1")?, ExposureClass::WeaklyExposed);
    assert_eq!(classify(&owner, "2000", "2")?, ExposureClass::WeaklyExposed);
    assert_eq!(
        classify(&owner, "1024 * 512", "2")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn an_input_at_an_arithmetic_module_constant_keeps_credit() -> Result<(), String> {
    let owner = chain_under("KB = 1024\nMB = 1024**2", "KB", "MB");
    for argument in ["1048576", "1024**2", "2 * 1024**2"] {
        assert_eq!(
            classify(&owner, argument, "11")?,
            ExposureClass::Exposed,
            "{argument}"
        );
    }
    Ok(())
}

#[test]
fn an_arithmetic_module_constant_that_may_hold_another_value_keeps_credit() -> Result<(), String> {
    for prelude in [
        // Bound twice.
        "KB = 1024\nMB = 1024**2\nMB = 4096",
        // Rebound under a condition.
        "import os\nKB = 1024\nMB = 1024**2\nif os.name == 'nt':\n    MB = 4096",
        // Written by a function through `global`.
        "KB = 1024\nMB = 1024**2\n\n\ndef widen():\n    global MB\n    MB = 4096",
        // Arithmetic this reader does not model, or over a name.
        "KB = 1024\nMB = 2048 * 1024 // 2",
        "KB = 1024\nMB = KB * 1024",
        "KB = 1024\nMB = 1 << 20",
    ] {
        let owner = chain_under(prelude, "KB", "MB");
        assert_eq!(
            classify(&owner, "2000", "2")?,
            ExposureClass::Exposed,
            "{prelude}"
        );
    }
    Ok(())
}
