#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Boundary readers must not treat string content as predicate code (#22316).

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::no_behavior::multi_line_string_line_ranges;
use super::owners_tests::{extract_owners, extract_tests};
use super::workspace::line_is_in_ranges;
use super::*;
use std::path::Path;

fn no_behavior_in_string(source: &str, line: usize) -> PythonNoBehaviorContext<'static> {
    let new_line_in_multiline_string =
        multi_line_string_line_ranges(source).is_none_or(|ranges| line_is_in_ranges(line, &ranges));
    PythonNoBehaviorContext {
        new_line_in_multiline_string,
        sole_line_replacement: true,
        ..PythonNoBehaviorContext::default()
    }
}

fn classify_string_edit(
    owner_source: &str,
    line: usize,
    old: &str,
    new: &str,
    test_source: &str,
) -> Result<Finding, String> {
    let owners = extract_owners(Path::new("src/check.py"), owner_source);
    let tests = extract_tests(Path::new("tests/test_check.py"), test_source);
    let no_behavior = no_behavior_in_string(owner_source, line);
    classify_change_with_context(
        Path::new("src/check.py"),
        line,
        new,
        Some(old),
        &owners,
        &tests,
        no_behavior,
        Some(owner_source),
    )
    .ok_or_else(|| "expected a finding".to_string())
}

const OWNER_DOUBLE: &str = "def check(a, b):\n    return \"\"\"\nif b == 1:\n\"\"\"\n";

#[test]
fn condition_text_inside_a_returned_double_quoted_string_is_exposed() -> Result<(), String> {
    let finding = classify_string_edit(
        OWNER_DOUBLE,
        3,
        "if b == 1:",
        "if b == 2:",
        "from src.check import check\n\n\ndef test_check():\n    assert check(1, 0) == \"\\nif b == 1:\\n\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn elif_inside_a_returned_single_quoted_string_is_exposed() -> Result<(), String> {
    let owner = "def check(a, b):\n    return '''\nelif x < 5:\n'''\n";
    let finding = classify_string_edit(
        owner,
        3,
        "elif x < 5:",
        "elif x < 6:",
        "from src.check import check\n\n\ndef test_check():\n    assert check(0, 0) == \"\\nelif x < 5:\\n\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn relational_text_inside_a_returned_string_is_exposed() -> Result<(), String> {
    let owner = "def check(a, b):\n    return \"\"\"\nif b >= 10:\n\"\"\"\n";
    let finding = classify_string_edit(
        owner,
        3,
        "if b >= 10:",
        "if b >= 11:",
        "from src.check import check\n\n\ndef test_check():\n    assert check(1, 0) == \"\\nif b >= 10:\\n\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_real_predicate_before_the_string_stays_a_boundary() -> Result<(), String> {
    let owner = "def check(a, b):\n    if b == 1:\n        pass\n    return \"\"\"\ntext\n\"\"\"\n";
    let finding = classify_string_edit(
        owner,
        2,
        "    if b == 1:",
        "    if b == 2:",
        "from src.check import check\n\n\ndef test_check():\n    assert check(1, 0) == \"\\ntext\\n\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|d| !d.value.is_empty()),
        "boundary miss expected: {:?}",
        finding.activation.missing_discriminators
    );
    Ok(())
}

#[test]
fn string_content_without_a_return_value_assertion_stays_weak() -> Result<(), String> {
    let finding = classify_string_edit(
        OWNER_DOUBLE,
        3,
        "if b == 1:",
        "if b == 2:",
        "from src.check import check\n\n\ndef test_check():\n    check(1, 0)\n",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn old_line_inside_a_closing_string_span_abstains_on_both_sides() -> Result<(), String> {
    // Edit moves the closing delimiter: old inner line was string content on
    // both sides of the diff pairing.
    let old_owner = "def check(a, b):\n    return \"\"\"\\nif b == 1:\n\"\"\"\n";
    let new_owner = "def check(a, b):\n    return \"\"\"\nif b == 2:\n\"\"\"\n";
    let no_behavior = {
        let new_in = multi_line_string_line_ranges(new_owner)
            .is_none_or(|ranges| line_is_in_ranges(3, &ranges));
        let old_in = multi_line_string_line_ranges(old_owner)
            .is_none_or(|ranges| line_is_in_ranges(3, &ranges));
        PythonNoBehaviorContext {
            new_line_in_multiline_string: new_in || old_in,
            sole_line_replacement: true,
            ..PythonNoBehaviorContext::default()
        }
    };
    let owners = extract_owners(Path::new("src/check.py"), new_owner);
    let tests = extract_tests(
        Path::new("tests/test_check.py"),
        "from src.check import check\n\n\ndef test_check():\n    assert check(1, 0) == \"\\nif b == 1:\\n\"\n",
    );
    let finding = classify_change_with_context(
        Path::new("src/check.py"),
        3,
        "if b == 2:",
        Some("if b == 1:"),
        &owners,
        &tests,
        no_behavior,
        Some(new_owner),
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}
