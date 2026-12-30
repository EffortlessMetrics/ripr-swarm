#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Boundary readers must not treat string content as predicate code (#22316).

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::no_behavior::{
    boundary_readers_abstain_multiline_string, multiline_string_return_literal_interior,
};
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

fn no_behavior_in_string(source: &str, line: usize) -> PythonNoBehaviorContext<'static> {
    PythonNoBehaviorContext {
        multiline_string_boundary_abstain: boundary_readers_abstain_multiline_string(
            source,
            line,
            Some(source),
            Some(line),
        ),
        multiline_string_return_literal_interior: multiline_string_return_literal_interior(
            source,
            line,
            Some(source),
            Some(line),
        )
        .unwrap_or(false),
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
fn a_predicate_on_the_string_opening_line_stays_a_boundary() -> Result<(), String> {
    let owner = "def pick(n):\n    return \"small\" if n < 1 else \"\"\"\nrest\n\"\"\"\n";
    let finding = classify_string_edit(
        owner,
        2,
        "    return \"small\" if n < 1 else \"\"\"",
        "    return \"small\" if n <= 1 else \"\"\"",
        "from src.check import pick\n\n\ndef test_pick():\n    assert pick(0) == \"small\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn old_line_inside_a_closing_string_span_abstains_on_both_sides() -> Result<(), String> {
    let old_owner = "def check(a, b):\n    return \"\"\"\nif b == 1:\n\"\"\"\n";
    let new_owner = "def check(a, b):\n    return \"\"\"\nif b == 2:\n\"\"\"\n";
    let no_behavior = PythonNoBehaviorContext {
        multiline_string_boundary_abstain: boundary_readers_abstain_multiline_string(
            new_owner,
            3,
            Some(old_owner),
            Some(3),
        ),
        multiline_string_return_literal_interior: multiline_string_return_literal_interior(
            new_owner,
            3,
            Some(old_owner),
            Some(3),
        )
        .unwrap_or(false),
        sole_line_replacement: true,
        ..PythonNoBehaviorContext::default()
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

#[test]
fn assigned_multiline_string_content_stays_weakly_exposed() -> Result<(), String> {
    let owner = "def words(value):\n    text = '''\nif b == 1:\n'''\n    return str(len(text))\n";
    let finding = classify_string_edit(
        owner,
        3,
        "if b == 1:",
        "if b == 2:",
        "from src.check import words\n\n\ndef test_words():\n    assert words(0) == \"16\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn return_like_assignment_name_is_not_a_returned_literal() -> Result<(), String> {
    let owner =
        "def check():\n    return_value = '''\nif b == 1:\n'''\n    return len(return_value)\n";
    let finding = classify_string_edit(
        owner,
        3,
        "if b == 1:",
        "if b == 2:",
        "from src.check import check\n\n\ndef test_check():\n    assert check() == 12\n",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn multiline_literal_passed_to_a_call_is_not_returned() -> Result<(), String> {
    let owner = "def check():\n    return len(log('''\nif b == 1:\n'''))\n\ndef log(value):\n    return value\n";
    let finding = classify_string_edit(
        owner,
        3,
        "if b == 1:",
        "if b == 2:",
        "from src.check import check\n\n\ndef test_check():\n    assert check() == 12\n",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn parenthesized_return_on_the_next_line_is_exposed() -> Result<(), String> {
    let owner = "def check():\n    return (\n        \"\"\"\nif b == 1:\n\"\"\"\n    )\n";
    let finding = classify_string_edit(
        owner,
        4,
        "if b == 1:",
        "if b == 2:",
        "from src.check import check\n\n\ndef test_check():\n    assert check() == \"\\nif b == 1:\\n\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn conditional_return_block_is_exposed() -> Result<(), String> {
    let owner =
        "def check(flag):\n    if flag:\n        return '''\nif b == 1:\n'''\n    return ''\n";
    let finding = classify_string_edit(
        owner,
        4,
        "if b == 1:",
        "if b == 2:",
        "from src.check import check\n\n\ndef test_check():\n    assert check(True) == \"\\nif b == 1:\\n\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn assigned_literal_returned_later_stays_conservative() -> Result<(), String> {
    let owner = "def check():\n    text = '''\nif b == 1:\n'''\n    return text\n";
    let finding = classify_string_edit(
        owner,
        3,
        "if b == 1:",
        "if b == 2:",
        "from src.check import check\n\n\ndef test_check():\n    assert check() == \"\\nif b == 1:\\n\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn returned_multiline_f_string_interior_is_exposed() -> Result<(), String> {
    let owner = "def check(x):\n    return f\"\"\"\nif b == {x}:\n\"\"\"\n";
    let finding = classify_string_edit(
        owner,
        3,
        "if b == {x}:",
        "if b == {x + 1}:",
        "from src.check import check\n\n\ndef test_check():\n    assert check(1) == \"\\nif b == 1:\\n\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn returned_multiline_bytes_interior_is_exposed() -> Result<(), String> {
    let owner = "def check():\n    return b\"\"\"\nif b == 1:\n\"\"\"\n";
    let finding = classify_string_edit(
        owner,
        3,
        "if b == 1:",
        "if b == 2:",
        "from src.check import check\n\n\ndef test_check():\n    assert check() == b\"\\nif b == 1:\\n\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn old_side_returned_interior_pins_pairing_when_new_is_not_interior() -> Result<(), String> {
    let old_owner = "def check():\n    return '''\nif b == 1:\n'''\n";
    let new_owner = "def check():\n    return \"\\nif b == 1:\\n\"\n";
    assert_eq!(
        super::no_behavior::multiline_string_return_literal_interior(
            new_owner,
            2,
            Some(old_owner),
            Some(3)
        )
        .unwrap_or(false),
        true
    );
    let no_behavior = PythonNoBehaviorContext {
        multiline_string_boundary_abstain:
            super::no_behavior::boundary_readers_abstain_multiline_string(
                new_owner,
                2,
                Some(old_owner),
                Some(3),
            ),
        multiline_string_return_literal_interior:
            super::no_behavior::multiline_string_return_literal_interior(
                new_owner,
                2,
                Some(old_owner),
                Some(3),
            )
            .unwrap_or(false),
        sole_line_replacement: true,
        ..PythonNoBehaviorContext::default()
    };
    let owners = extract_owners(Path::new("src/check.py"), new_owner);
    let tests = extract_tests(
        Path::new("tests/test_check.py"),
        "from src.check import check\n\n\ndef test_check():\n    assert check() == \"\\nif b == 1:\\n\"\n",
    );
    let finding = classify_change_with_context(
        Path::new("src/check.py"),
        2,
        "    return \"\\nif b == 1:\\n\"",
        Some("    return '''"),
        &owners,
        &tests,
        no_behavior,
        Some(new_owner),
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}
