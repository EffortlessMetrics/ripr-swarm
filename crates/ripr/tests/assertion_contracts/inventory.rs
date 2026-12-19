//! Retain the 123 old-layout cases from Linux run 46574452185/1 and 11 later main cases.
//! Baseline: 140146205b60355a20a6d9ee269c0bcedf48871b; the group was accepted.
//! Each `assertion_contracts::<module>::<name>` entry maps old binary
//! `ripr::<module>`, test `<name>`, to binary `ripr::assertion_contracts`.
//! The source suites remain unconditional; this checks inventory, not performance.

use std::process::Command;

const EXPECTED_CASES: &[&str] = &[
    "assertion_contracts::assertion_helper_credit::a_test_file_declared_only_by_an_unbuilt_module_does_not_expose",
    "assertion_contracts::assertion_helper_credit::a_test_file_declared_through_a_built_chain_still_exposes",
    "assertion_contracts::assertion_helper_credit::cloned_callbacks_keep_repo_audit_oracles_on_repeated_analysis",
    "assertion_contracts::assertion_helper_credit::cloned_unused_callbacks_have_no_public_observation_or_oracle",
    "assertion_contracts::assertion_helper_credit::declared_integration_helper_with_autotests_false_still_exposes",
    "assertion_contracts::assertion_helper_credit::examples_tests_check_helper_does_not_expose",
    "assertion_contracts::assertion_helper_credit::excluded_nested_package_integration_helper_does_not_expose",
    "assertion_contracts::assertion_helper_credit::harness_false_integration_helper_does_not_expose",
    "assertion_contracts::assertion_helper_credit::helper_asserting_on_something_else_reads_as_the_inline_assertion",
    "assertion_contracts::assertion_helper_credit::helper_ignoring_its_arguments_does_not_take_the_callers_boundary",
    "assertion_contracts::assertion_helper_credit::integration_assert_macro_helper_does_not_expose",
    "assertion_contracts::assertion_helper_credit::integration_contains_helper_does_not_expose",
    "assertion_contracts::assertion_helper_credit::integration_file_shadowed_by_an_explicit_test_target_does_not_expose",
    "assertion_contracts::assertion_helper_credit::integration_file_that_no_explicit_test_target_shadows_still_exposes",
    "assertion_contracts::assertion_helper_credit::integration_helper_path_qualified_owner_does_not_expose",
    "assertion_contracts::assertion_helper_credit::integration_helper_that_names_the_owner_twice_does_not_expose",
    "assertion_contracts::assertion_helper_credit::integration_target_check_helper_exposes_the_changed_predicate",
    "assertion_contracts::assertion_helper_credit::invoked_literal_and_ordinary_value_clones_keep_public_oracles",
    "assertion_contracts::assertion_helper_credit::nested_package_integration_helper_exposes_the_changed_predicate",
    "assertion_contracts::assertion_helper_credit::nested_tests_support_check_helper_does_not_expose",
    "assertion_contracts::assertion_helper_credit::nested_tests_support_tests_check_helper_does_not_expose",
    "assertion_contracts::assertion_helper_credit::production_top_level_check_helper_does_not_expose",
    "assertion_contracts::assertion_helper_credit::required_features_default_enabled_integration_helper_exposes",
    "assertion_contracts::assertion_helper_credit::required_features_unmet_integration_helper_does_not_expose",
    "assertion_contracts::assertion_helper_credit::returned_helper_keeps_execution_binding_and_value_refusals",
    "assertion_contracts::assertion_helper_credit::returned_helper_panic_assertion_exposes_even_when_result_is_discarded",
    "assertion_contracts::assertion_helper_credit::src_tests_module_check_helper_does_not_expose",
    "assertion_contracts::assertion_helper_credit::submodule_of_a_built_integration_root_still_exposes",
    "assertion_contracts::assertion_helper_credit::submodule_of_a_shadowed_integration_root_does_not_expose",
    "assertion_contracts::assertion_helper_credit::test_false_integration_helper_does_not_expose",
    "assertion_contracts::assertion_helper_credit::test_false_parent_path_spelling_helper_does_not_expose",
    "assertion_contracts::assertion_helper_credit::undeclared_integration_helper_with_autotests_false_does_not_expose",
    "assertion_contracts::assertion_refusal_miss_split::explain_recommends_replacing_only_the_inert_assertion",
    "assertion_contracts::assertion_refusal_miss_split::shadowed_assert_macro_emits_inert_miss",
    "assertion_contracts::block_on_async_block_assertions::a_block_on_inside_an_async_test_stays_refused",
    "assertion_contracts::block_on_async_block_assertions::a_block_that_may_not_run_to_its_assertions_credits_nothing",
    "assertion_contracts::block_on_async_block_assertions::a_crate_qualified_block_on_runs_the_async_block",
    "assertion_contracts::block_on_async_block_assertions::a_weak_assertion_inside_block_on_stays_weak",
    "assertion_contracts::block_on_async_block_assertions::the_fixture_pins_the_owner_when_the_asserts_sit_in_the_test_body",
    "assertion_contracts::check_helper_argument_pins::a_boolean_owner_pin_pairs_only_the_tests_sole_bound_boundary_call",
    "assertion_contracts::check_helper_argument_pins::a_direct_template_rendering_pins_a_scalar_owner",
    "assertion_contracts::check_helper_argument_pins::a_helper_comparing_its_parameters_pins_the_arguments_the_test_passes",
    "assertion_contracts::check_helper_argument_pins::a_later_genuine_pin_counts_after_a_wrong_owner_call",
    "assertion_contracts::check_helper_argument_pins::a_propagated_fallible_helper_call_pins_the_arguments_the_test_passes",
    "assertion_contracts::check_helper_argument_pins::a_propagated_fallible_helper_call_reads_a_boolean_literal_expected_value",
    "assertion_contracts::check_helper_argument_pins::decoy_helper_arguments_lend_no_pin",
    "assertion_contracts::check_helper_argument_pins::discarded_nonpropagated_and_wrong_fallible_helper_calls_do_not_pin_the_owner",
    "assertion_contracts::dead_context_assertion_admission::boolean_assert_with_nested_macro_operand_credits_only_when_it_runs_and_cannot_exit",
    "assertion_contracts::dead_context_assertion_admission::dead_context_assertions_never_credit_and_live_ones_keep_credit",
    "assertion_contracts::dead_context_assertion_admission::helper_borne_assertions_keep_credit_for_every_admitted_macro",
    "assertion_contracts::debug_assertion_limit::a_debug_assert_eq_owner_pin_reads_as_a_profile_limit",
    "assertion_contracts::debug_assertion_limit::a_debug_assert_eq_reads_as_its_assert_eq_twin_or_a_profile_limit",
    "assertion_contracts::debug_assertion_limit::a_debug_assert_eq_under_an_unproved_root_is_not_a_profile_limit",
    "assertion_contracts::debug_assertion_limit::a_debug_check_never_earns_exposed_in_any_family",
    "assertion_contracts::debug_assertion_limit::a_predicate_debug_check_keeps_the_off_boundary_gap_its_twin_keeps",
    "assertion_contracts::debug_assertion_limit::a_should_panic_test_with_a_debug_check_keeps_its_panic_outcome_limit",
    "assertion_contracts::debug_assertion_limit::an_error_path_pin_reads_as_a_profile_limit_only_when_it_names_the_variant",
    "assertion_contracts::debug_assertion_limit::other_debug_checks_keep_their_gap",
    "assertion_contracts::helper_oracle_confirmation::body_assertion_naming_the_owner_parameter_is_confirmed",
    "assertion_contracts::helper_oracle_confirmation::body_assertion_without_a_shared_token_is_unconfirmed",
    "assertion_contracts::helper_oracle_confirmation::helper_assertion_naming_the_owner_parameter_matches_the_body_spelling",
    "assertion_contracts::helper_oracle_confirmation::helper_assertion_without_a_shared_token_is_unconfirmed",
    "assertion_contracts::inline_const_assertion_probe_family::added_inline_const_assertion_is_not_a_runtime_predicate",
    "assertion_contracts::inline_const_assertion_probe_family::added_split_inline_const_assertion_is_not_a_runtime_predicate",
    "assertion_contracts::inline_const_assertion_probe_family::deleted_line_above_a_split_block_is_not_a_build_time_check",
    "assertion_contracts::inline_const_assertion_probe_family::edited_inline_const_assertion_is_not_a_runtime_predicate",
    "assertion_contracts::inline_const_assertion_probe_family::edited_split_assertion_arguments_are_not_a_runtime_predicate",
    "assertion_contracts::inline_const_assertion_probe_family::edited_split_inline_const_assertion_is_not_a_runtime_predicate",
    "assertion_contracts::inline_const_assertion_probe_family::split_value_const_block_keeps_its_predicate_reading",
    "assertion_contracts::inline_const_assertion_probe_family::value_const_block_keeps_its_predicate_reading",
    "assertion_contracts::literal_only_assertion_credit::a_dropped_literal_never_hands_the_fallback_to_an_unrelated_sibling",
    "assertion_contracts::literal_only_assertion_credit::a_dropped_literal_never_lowers_an_assertion_that_reads_the_owner",
    "assertion_contracts::literal_only_assertion_credit::a_guarded_literal_assertion_keeps_its_guards_reading",
    "assertion_contracts::literal_only_assertion_credit::a_literal_only_assertion_beside_a_bare_call_gives_no_weak_credit",
    "assertion_contracts::literal_only_assertion_credit::a_rebound_owner_binding_fails_closed_beside_a_dropped_literal",
    "assertion_contracts::literal_only_assertion_credit::an_unconditional_literal_assertion_never_lowers_the_implicit_reading",
    "assertion_contracts::literal_only_assertion_credit::assertions_that_read_the_owner_keep_their_class",
    "assertion_contracts::local_macro_assertion_expansion::a_transcriber_that_makes_its_own_call_is_never_credited",
    "assertion_contracts::local_macro_assertion_expansion::a_wrapped_assertion_classifies_exactly_like_the_written_out_one",
    "assertion_contracts::local_macro_assertion_expansion::an_exactly_expandable_wrapper_reads_as_its_assertion",
    "assertion_contracts::local_macro_assertion_expansion::shapes_that_do_not_expand_exactly_keep_the_macro_limitation",
    "assertion_contracts::match_arm_assert_admission::direct_and_eager_helper_assertions_remain_admitted",
    "assertion_contracts::match_arm_assert_admission::grouped_and_nested_imports_binding_the_std_root_keep_the_glob_foreign",
    "assertion_contracts::match_arm_assert_admission::plain_import_binding_the_std_root_keeps_the_glob_foreign",
    "assertion_contracts::match_arm_assert_admission::self_import_binding_the_std_root_keeps_the_glob_foreign",
    "assertion_contracts::match_arm_assert_admission::shadowed_and_deferred_helper_assertions_are_refused",
    "assertion_contracts::match_arm_assert_admission::shadowed_and_skipped_assertions_are_refused",
    "assertion_contracts::match_arm_assert_admission::shadowed_reachable_unrevealed_assertion_names_its_macro_in_all_formats",
    "assertion_contracts::match_arm_assert_admission::unestablished_plain_assertion_names_its_macro_in_human_and_json",
    "assertion_contracts::match_arm_assert_admission::unrelated_assertion_remains_unconfirmed",
    "assertion_contracts::parser_assertion_provenance::direct_reason_oracle_keeps_credit_beside_the_decoy",
    "assertion_contracts::parser_assertion_provenance::unrelated_reason_literal_cannot_supply_parser_discrimination",
    "assertion_contracts::partialeq_assert_dispatch::a_constructor_named_call_returning_another_type_is_not_a_key",
    "assertion_contracts::partialeq_assert_dispatch::a_custom_ne_means_assert_ne_does_not_run_eq",
    "assertion_contracts::partialeq_assert_dispatch::a_debug_only_assertion_reaches_the_changed_eq",
    "assertion_contracts::partialeq_assert_dispatch::a_file_declaring_two_keys_is_ambiguous_for_the_nested_owner",
    "assertion_contracts::partialeq_assert_dispatch::a_fixture_word_in_an_unrelated_test_is_not_an_opaque_fixture",
    "assertion_contracts::partialeq_assert_dispatch::a_fixture_word_in_the_reaching_test_still_stops_the_reading",
    "assertion_contracts::partialeq_assert_dispatch::a_generic_partial_eq_is_not_a_same_type_comparison",
    "assertion_contracts::partialeq_assert_dispatch::a_local_partial_eq_trait_is_not_std_equality",
    "assertion_contracts::partialeq_assert_dispatch::a_macro_use_attribute_is_not_credited",
    "assertion_contracts::partialeq_assert_dispatch::a_macro_use_in_another_workspace_file_is_not_credited",
    "assertion_contracts::partialeq_assert_dispatch::a_name_only_eq_call_does_not_hide_the_macro_dispatch",
    "assertion_contracts::partialeq_assert_dispatch::a_non_partial_eq_owner_keeps_the_fixture_stop_reason_from_every_related_test",
    "assertion_contracts::partialeq_assert_dispatch::a_non_std_partial_eq_import_or_glob_is_not_credited",
    "assertion_contracts::partialeq_assert_dispatch::a_pattern_rebinding_of_an_operand_is_not_credited",
    "assertion_contracts::partialeq_assert_dispatch::a_shadowing_let_in_a_nested_block_leaves_the_binding_ambiguous",
    "assertion_contracts::partialeq_assert_dispatch::a_test_module_key_shadow_never_reaches_the_production_eq",
    "assertion_contracts::partialeq_assert_dispatch::a_user_assert_eq_in_another_workspace_file_is_not_credited",
    "assertion_contracts::partialeq_assert_dispatch::a_user_assert_eq_macro_is_not_the_std_comparison",
    "assertion_contracts::partialeq_assert_dispatch::an_assert_eq_inside_an_opaque_property_macro_is_not_credited",
    "assertion_contracts::partialeq_assert_dispatch::an_assert_eq_over_two_keys_reaches_the_changed_eq",
    "assertion_contracts::partialeq_assert_dispatch::an_import_that_may_name_another_key_is_not_credited",
    "assertion_contracts::partialeq_assert_dispatch::an_imported_assert_eq_macro_is_not_credited",
    "assertion_contracts::partialeq_assert_dispatch::closure_if_let_and_match_rebinding_are_not_credited",
    "assertion_contracts::partialeq_assert_dispatch::comparisons_that_do_not_establish_the_key_type_stay_unrelated",
    "assertion_contracts::partialeq_assert_dispatch::qualified_std_assert_eq_is_the_std_comparison",
    "assertion_contracts::partialeq_assert_dispatch::reaching_eq_through_assert_eq_moves_no_class_beyond_an_explicit_eq_call",
    "assertion_contracts::predicate_constant_assertion::a_callee_whose_identity_or_closure_is_unestablished_keeps_the_earlier_reading",
    "assertion_contracts::predicate_constant_assertion::a_constant_assertion_on_another_pure_function_credits_no_observation",
    "assertion_contracts::predicate_constant_assertion::a_helper_or_argument_that_may_carry_state_keeps_the_earlier_reading",
    "assertion_contracts::predicate_constant_assertion::an_owner_assertion_beside_a_constant_keeps_its_credit",
    "assertion_contracts::predicate_record_field_masked::a_bare_assert_on_anything_else_stays_weak",
    "assertion_contracts::predicate_record_field_masked::a_bare_assert_on_the_changed_bool_field_is_exposed",
    "assertion_contracts::predicate_record_field_masked::a_read_of_another_field_of_the_returned_record_is_not_exposed",
    "assertion_contracts::predicate_record_field_masked::a_read_of_the_changed_field_or_the_whole_record_stays_exposed",
    "assertion_contracts::refused_assertion_beside_weak_oracle::an_analyzer_limit_refusal_beside_a_weak_oracle_is_not_a_gap",
    "assertion_contracts::rust_assertion_provider_macro_inventory::provider_assertion_macro_inventory_matches_current_behavior",
    "assertion_contracts::try_operand_in_test_assertion::a_try_in_an_assertion_operand_of_a_result_test_pins_like_a_root_try",
    "assertion_contracts::try_operand_in_test_assertion::a_try_whose_error_may_be_discarded_keeps_the_assertion_uncredited",
    "assertion_contracts::unread_assertion_macro_row::an_invoked_local_wrapper_names_the_macro_it_wraps",
    "assertion_contracts::unread_assertion_macro_row::an_unread_assertion_macro_is_not_read_as_missing_an_assertion",
    "assertion_contracts::unread_assertion_macro_row::bindings_before_a_standard_assertion_name_only_the_unread_wrapper",
    "assertion_contracts::unread_assertion_macro_row::other_shapes_keep_the_absence_claim",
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
    let mut expected = EXPECTED_CASES.to_vec();
    expected.push("assertion_contracts::inventory::native_inventory_matches_baseline");
    expected.sort_unstable();
    assert_eq!(native_cases(false)?, expected);
    assert_eq!(native_cases(true)?, Vec::<String>::new());
    Ok(())
}
