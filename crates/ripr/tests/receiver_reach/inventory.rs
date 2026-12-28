//! Freeze the 33 old-layout cases observed on Linux in run 46538753546/1.
//! Baseline: 87d97c91aab0dca424fc3d059c4207215512fabf; the group failed elsewhere.
//! Each `receiver_reach::<module>::<name>` entry maps old binary
//! `ripr::<module>`, test `<name>`, to binary `ripr::receiver_reach`.
//! The source suites remain unconditional; this checks inventory, not performance.

use std::process::Command;

const ORIGINAL_CASES: &[&str] = &[
    "receiver_reach::crate_qualified_receiver::crate_qualified_receiver_of_a_same_named_type_in_another_module_gets_no_direct_call",
    "receiver_reach::crate_qualified_receiver::crate_qualified_receiver_of_the_only_type_in_a_module_stays_a_direct_owner_call",
    "receiver_reach::crate_qualified_receiver::enum_variant_spelling_is_not_a_constructor_receiver",
    "receiver_reach::crate_qualified_receiver::foreign_crate_qualified_receiver_keeps_no_direct_call",
    "receiver_reach::crate_qualified_receiver::function_local_namesake_type_method_gets_no_credit",
    "receiver_reach::crate_qualified_receiver::imported_constructor_receiver_is_the_unchanged_control",
    "receiver_reach::crate_qualified_receiver::local_module_shadowing_the_crate_name_keeps_no_direct_call",
    "receiver_reach::crate_qualified_receiver::own_crate_qualified_constructor_receiver_is_a_direct_owner_call",
    "receiver_reach::crate_qualified_receiver::renamed_import_of_the_crate_name_keeps_no_direct_call",
    "receiver_reach::crate_qualified_receiver::test_module_child_file_needs_the_library_to_own_the_name",
    "receiver_reach::local_receiver_helper_reach::constructor_of_another_type_mentioning_the_owner_type_stays_unrelated",
    "receiver_reach::local_receiver_helper_reach::control_direct_call_in_the_test_body_is_related",
    "receiver_reach::local_receiver_helper_reach::direct_call_on_a_foreign_imported_same_named_type_stays_unrelated",
    "receiver_reach::local_receiver_helper_reach::direct_call_through_a_local_module_reexport_stays_related",
    "receiver_reach::local_receiver_helper_reach::direct_call_with_other_imports_stays_related",
    "receiver_reach::local_receiver_helper_reach::helper_building_its_own_receiver_is_credited_as_a_direct_owner_call",
    "receiver_reach::local_receiver_helper_reach::helper_with_two_call_sites_stays_unrelated",
    "receiver_reach::local_receiver_helper_reach::imported_type_name_in_the_helper_file_stays_unrelated",
    "receiver_reach::local_receiver_helper_reach::mut_self_owner_stays_unrelated",
    "receiver_reach::local_receiver_helper_reach::rebound_local_receiver_stays_unrelated",
    "receiver_reach::local_receiver_helper_reach::typed_parameter_helper_in_an_integration_test_file_is_not_yet_credited",
    "receiver_reach::method_helper_reach::foreign_qualified_entry_assertion_is_not_credited",
    "receiver_reach::method_helper_reach::imported_same_named_constructor_does_not_bind",
    "receiver_reach::method_helper_reach::match_arm_through_entry_is_not_credited_without_selection",
    "receiver_reach::method_helper_reach::nested_comparison_return_is_not_credited",
    "receiver_reach::method_helper_reach::projected_entry_value_is_not_credited",
    "receiver_reach::method_helper_reach::public_entry_exact_assertion_credits_private_method",
    "receiver_reach::method_helper_reach::self_computed_entry_expectation_is_not_credited",
    "receiver_reach::method_helper_reach::smoke_assertion_through_entry_stays_weak",
    "receiver_reach::method_helper_reach::transformed_tail_method_result_is_not_credited",
    "receiver_reach::method_helper_reach::variable_receiver_entry_lends_reach_and_no_credit",
    "receiver_reach::method_helper_reach::wrong_owner_method_is_not_credited",
    "receiver_reach::method_helper_reach::wrong_receiver_tail_forwarding_is_not_credited",
];

fn native_cases(ignored_only: bool) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut command = Command::new(std::env::current_exe()?);
    command.args(["--list", "--format=terse"]);
    if ignored_only {
        command.arg("--ignored");
    }
    let output = command.output()?;
    assert!(
        output.status.success(),
        "libtest listing failed: {output:?}"
    );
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
    expected.push("receiver_reach::inventory::native_inventory_matches_baseline");
    expected.sort_unstable();
    assert_eq!(native_cases(false)?, expected);
    assert_eq!(native_cases(true)?, Vec::<String>::new());
    Ok(())
}
