//! Accepted baseline 140146205b60355a20a6d9ee269c0bcedf48871b, Linux,
//! default features, run 46574452185 attempt 1. All 31 original cases passed.
//! Each entry maps old binary `ripr::<module>`, test `<name>`, to
//! `ripr::rust_test_attribute_contracts`, test `<module>::<name>`.
//! No original case was ignored; feature and platform gates are unchanged.

use std::process::Command;

const ORIGINAL_CASES: &[&str] = &[
    "rstest_named_case_rows::a_named_row_at_the_changed_boundary_is_credited",
    "rstest_named_case_rows::named_rows_off_the_boundary_are_not_credited",
    "test_case_arrow_expected_value::a_body_with_statements_is_not_the_compared_value",
    "test_case_arrow_expected_value::a_character_expectation_is_not_read",
    "test_case_arrow_expected_value::a_computed_expectation_is_not_read",
    "test_case_arrow_expected_value::a_function_with_one_unreadable_row_reads_none_of_its_rows",
    "test_case_arrow_expected_value::a_literal_row_compared_with_the_returned_owner_value_is_credited",
    "test_case_arrow_expected_value::a_matcher_or_predicate_expectation_is_not_a_literal_comparison",
    "test_case_arrow_expected_value::a_negated_row_argument_keeps_its_sign_as_a_receiver",
    "test_case_arrow_expected_value::a_parameter_count_that_the_row_does_not_fill_is_not_read",
    "test_case_arrow_expected_value::a_parameter_the_body_may_rebind_or_read_through_a_field_is_not_read",
    "test_case_arrow_expected_value::a_row_argument_that_is_not_a_literal_is_not_read",
    "test_case_arrow_expected_value::a_row_that_misses_the_changed_branch_earns_no_credit_from_its_siblings",
    "test_case_arrow_expected_value::a_row_that_the_harness_does_not_compare_is_not_read",
    "test_case_arrow_expected_value::a_row_whose_input_cannot_tell_the_edit_apart_is_not_credited",
    "test_case_arrow_expected_value::a_single_row_is_credited_like_two",
    "test_case_arrow_expected_value::an_unimported_test_case_attribute_is_not_trusted",
    "test_case_arrow_expected_value::every_plain_literal_spelling_is_credited",
    "test_case_arrow_expected_value::one_discriminating_row_among_coincident_rows_is_credited",
    "test_case_arrow_expected_value::the_crate_qualified_attribute_is_read_like_the_imported_one",
    "test_case_row_boundary_inputs::a_boundary_row_that_never_reaches_the_owner_is_not_credited",
    "test_case_row_boundary_inputs::a_row_at_the_changed_boundary_is_credited",
    "test_case_row_boundary_inputs::rows_off_the_boundary_are_not_credited",
    "test_log_test_attribute::a_test_log_test_pins_the_owner_like_the_attribute_it_wraps",
    "test_log_test_attribute::a_weak_assertion_under_a_test_log_test_stays_weak",
    "test_log_test_attribute::shapes_that_may_not_run_the_body_credit_nothing",
    "test_log_test_attribute::the_fixture_pins_the_owner_under_the_builtin_controls",
    "traced_test_attribute::a_traced_test_pins_the_owner_like_the_plain_test",
    "traced_test_attribute::a_weak_assertion_under_a_traced_test_stays_weak",
    "traced_test_attribute::shapes_that_may_not_be_the_macro_credit_nothing",
    "traced_test_attribute::the_fixture_pins_the_owner_without_the_attribute",
];

/// Cases written after that baseline.
const ADDED_CASES: &[&str] = &[
    // #23339
    "test_log_test_attribute::an_imported_test_attribute_reads_like_its_path",
];

fn native_cases(ignored_only: bool) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut command = Command::new(std::env::current_exe()?);
    command.args(["--list", "--format=terse"]);
    if ignored_only {
        command.arg("--ignored");
    }
    let output = command.output()?;
    if !output.status.success() {
        return Err(format!("libtest listing failed: {output:?}").into());
    }
    let listing = String::from_utf8(output.stdout)?;
    let mut cases = Vec::new();
    for line in listing.lines() {
        let name = line
            .strip_suffix(": test")
            .ok_or_else(|| format!("unexpected libtest entry: {line}"))?;
        cases.push(name.to_owned());
    }
    cases.sort_unstable();
    Ok(cases)
}

#[test]
fn native_inventory_matches_baseline() -> Result<(), Box<dyn std::error::Error>> {
    let mut expected = ORIGINAL_CASES.to_vec();
    expected.extend(ADDED_CASES);
    expected.push("inventory::native_inventory_matches_baseline");
    expected.sort_unstable();
    let actual = native_cases(false)?;
    if actual != expected {
        return Err(format!("native inventory changed: {actual:?}; expected {expected:?}").into());
    }
    let ignored = native_cases(true)?;
    if !ignored.is_empty() {
        return Err(format!("originally enabled cases became ignored: {ignored:?}").into());
    }
    Ok(())
}
