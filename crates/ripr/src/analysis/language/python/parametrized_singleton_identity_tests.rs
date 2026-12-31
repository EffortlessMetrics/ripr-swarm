#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! `assert … is expect` with singleton parametrize rows (#21865).

use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use crate::domain::{ExposureClass, OracleKind, OracleStrength};
use std::path::Path;

const MODULE: &str = "m.py";
const TESTS: &str = "test_m.py";
const PARSE_OWNER: &str = "def parse(value):\n    return value == \"yes\"\n";

fn parametrized_test(decorators: &str, body: &str) -> String {
    format!(
        "import pytest\nfrom m import parse\n\n\n{decorators}def test_parse(value, expect):\n{body}"
    )
}

fn oracle_strengths(decorators: &str, body: &str) -> Vec<(OracleKind, OracleStrength)> {
    let tests = parametrized_test(decorators, body);
    let extracted = extract_tests(Path::new(TESTS), &tests);
    assert_eq!(extracted.len(), 1);
    extracted[0]
        .assertions
        .iter()
        .map(|assertion| {
            (
                assertion.oracle_kind.clone(),
                assertion.oracle_strength.clone(),
            )
        })
        .collect()
}

const DEFAULT_DECORATORS: &str =
    "@pytest.mark.parametrize((\"value\", \"expect\"), [(\"YES\", True), (\"no\", False)])\n";

const EXACT: (OracleKind, OracleStrength) = (OracleKind::ExactValue, OracleStrength::Strong);
const WEAK: (OracleKind, OracleStrength) = (OracleKind::RelationalCheck, OracleStrength::Weak);

#[test]
fn gate_rewrite_skips_is_inside_string_literals() {
    let decorators = "@pytest.mark.parametrize(\"expect\", [True])\n";
    let tests = parametrized_test(decorators, "    assert parse(\"this is yes\") is expect\n");
    let extracted = extract_tests(Path::new(TESTS), &tests);
    assert_eq!(
        extracted[0].assertions[0].gate_text,
        "assert parse(\"this is yes\") == expect"
    );
}

#[test]
fn is_expect_with_all_bool_parametrize_rows_is_an_exact_pin() {
    let tests = parametrized_test(DEFAULT_DECORATORS, "    assert parse(value) is expect\n");
    let extracted = extract_tests(Path::new(TESTS), &tests);
    assert_eq!(
        (
            extracted[0].assertions[0].oracle_kind.clone(),
            extracted[0].assertions[0].oracle_strength.clone()
        ),
        EXACT
    );
    assert_eq!(
        extracted[0].assertions[0].gate_text,
        "assert parse(value) == expect"
    );
}

#[test]
fn expect_is_call_with_all_bool_rows_is_an_exact_pin() {
    let strengths = oracle_strengths(DEFAULT_DECORATORS, "    assert expect is parse(value)\n");
    assert_eq!(strengths, vec![EXACT]);
}

#[test]
fn mixed_true_false_and_none_rows_are_exact() {
    let decorators = "@pytest.mark.parametrize(\"expect\", [True, False, None])\n";
    let strengths = oracle_strengths(decorators, "    assert parse(\"YES\") is expect\n");
    assert_eq!(strengths, vec![EXACT]);
}

#[test]
fn pytest_param_wrapped_singleton_rows_are_exact() {
    let decorators =
        "@pytest.mark.parametrize(\"expect\", [pytest.param(True), pytest.param(False)])\n";
    let strengths = oracle_strengths(decorators, "    assert parse(\"YES\") is expect\n");
    assert_eq!(strengths, vec![EXACT]);
}

#[test]
fn equality_with_expect_stays_exact_without_the_identity_pass() {
    let strengths = oracle_strengths(DEFAULT_DECORATORS, "    assert parse(value) == expect\n");
    assert_eq!(strengths, vec![EXACT]);
}

#[test]
fn a_non_singleton_row_keeps_is_expect_weak() {
    for decorators in [
        "@pytest.mark.parametrize((\"value\", \"expect\"), [(\"YES\", True), (\"no\", \"no\")])\n",
        "@pytest.mark.parametrize(\"expect\", [True, 1])\n",
        "@pytest.mark.parametrize(\"expect\", [True, \"yes\"])\n",
    ] {
        let strengths = oracle_strengths(decorators, "    assert parse(value) is expect\n");
        assert_eq!(strengths, vec![WEAK], "{decorators}");
    }
}

#[test]
fn is_not_expect_stays_weak() {
    let strengths = oracle_strengths(
        DEFAULT_DECORATORS,
        "    assert parse(value) is not expect\n",
    );
    assert_eq!(strengths, vec![WEAK]);
}

#[test]
fn an_unparametrized_expect_name_stays_weak() {
    let tests = "from m import parse\n\n\nexpect = True\n\n\ndef test_parse():\n    assert parse(\"YES\") is expect\n";
    let extracted = extract_tests(Path::new(TESTS), tests);
    assert_eq!(extracted.len(), 1);
    assert_eq!(
        (
            extracted[0].assertions[0].oracle_kind.clone(),
            extracted[0].assertions[0].oracle_strength.clone()
        ),
        WEAK
    );
}

#[test]
fn dynamic_argvalues_keep_is_expect_weak() {
    let tests = "import pytest\nfrom m import load_rows, parse\nROWS = load_rows()\n\n\n@pytest.mark.parametrize((\"value\", \"expect\"), ROWS)\ndef test_parse(value, expect):\n    assert parse(value) is expect\n";
    let extracted = extract_tests(Path::new(TESTS), tests);
    assert_eq!(
        (
            extracted[0].assertions[0].oracle_kind.clone(),
            extracted[0].assertions[0].oracle_strength.clone()
        ),
        WEAK
    );
}

#[test]
fn a_local_name_on_the_value_side_keeps_is_expect_weak() {
    let strengths = oracle_strengths(
        DEFAULT_DECORATORS,
        "    got = parse(value)\n    assert got is expect\n",
    );
    assert_eq!(strengths, vec![WEAK]);
}

#[test]
fn a_parametrize_name_compared_to_itself_stays_weak() {
    let strengths = oracle_strengths(DEFAULT_DECORATORS, "    assert expect is expect\n");
    assert_eq!(strengths, vec![WEAK]);
}

#[test]
fn a_rebound_parametrize_name_stays_weak() {
    let strengths = oracle_strengths(
        DEFAULT_DECORATORS,
        "    expect = True\n    assert parse(value) is expect\n",
    );
    assert_eq!(strengths, vec![WEAK]);
}

#[test]
fn changed_predicate_is_exposed_for_issue_scenario() -> Result<(), String> {
    let tests = parametrized_test(DEFAULT_DECORATORS, "    assert parse(value) is expect\n");
    let owners = extract_owners(Path::new(MODULE), PARSE_OWNER);
    let extracted = extract_tests(Path::new(TESTS), &tests);
    let finding = classify_change(
        Path::new(MODULE),
        2,
        "    return value.lower() == \"yes\"",
        &owners,
        &extracted,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    if finding.class != ExposureClass::Exposed {
        return Err(format!("expected exposed, got {:?}", finding.class));
    }
    Ok(())
}

const LOWERCASE_YES_ROWS: &str =
    "@pytest.mark.parametrize((\"value\", \"expect\"), [(\"yes\", True), (\"no\", False)])\n";

fn classify_lowercase_rows(body: &str, new_line: &str) -> Result<ExposureClass, String> {
    let tests = parametrized_test(LOWERCASE_YES_ROWS, body);
    let owners = extract_owners(Path::new(MODULE), PARSE_OWNER);
    let extracted = extract_tests(Path::new(TESTS), &tests);
    let finding = classify_change_with_source(
        Path::new(MODULE),
        2,
        new_line,
        Some("    return value == \"yes\""),
        &owners,
        &extracted,
        Some(PARSE_OWNER),
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    Ok(finding.class)
}

#[test]
fn relational_is_expect_stays_weak_for_case_insensitive_edit() -> Result<(), String> {
    let tests = parametrized_test(LOWERCASE_YES_ROWS, "    assert parse(value) is expect\n");
    let owners = extract_owners(Path::new(MODULE), PARSE_OWNER);
    let mut extracted = extract_tests(Path::new(TESTS), &tests);
    // Skip the identity credit pass to simulate pre-#21865 oracle grading.
    for assertion in &mut extracted[0].assertions {
        assertion.oracle_kind = OracleKind::RelationalCheck;
        assertion.oracle_strength = OracleStrength::Weak;
    }
    let finding = classify_change_with_source(
        Path::new(MODULE),
        2,
        "    return value.lower() == \"yes\"",
        Some("    return value == \"yes\""),
        &owners,
        &extracted,
        Some(PARSE_OWNER),
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    if finding.class != ExposureClass::WeaklyExposed {
        return Err(format!(
            "weak relational is expect expected weakly_exposed, got {:?}",
            finding.class
        ));
    }
    Ok(())
}

#[test]
fn is_expect_uses_row_discrimination_like_equality_for_lowercase_rows() -> Result<(), String> {
    let class = classify_lowercase_rows(
        "    assert parse(value) is expect\n",
        "    return value.lower() == \"yes\"",
    )?;
    if class != ExposureClass::WeaklyExposed {
        return Err(format!(
            "expected weakly_exposed when rows do not vary the edit, got {:?}",
            class
        ));
    }
    Ok(())
}
