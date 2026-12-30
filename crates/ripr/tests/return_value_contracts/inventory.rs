//! Retain the 123 old-layout cases from Linux run 46574452185/1 and 19 later main cases.
//! Baseline: 140146205b60355a20a6d9ee269c0bcedf48871b; the group was accepted.
//! Each `return_value_contracts::<module>::<name>` entry maps old binary
//! `ripr::<module>`, test `<name>`, to binary `ripr::return_value_contracts`.
//! The source suites remain unconditional; this checks inventory, not performance.

use std::process::Command;

const EXPECTED_CASES: &[&str] = &[
    "return_value_contracts::awaited_matches_pin::a_bare_call_of_an_async_owner_in_matches_is_no_pin",
    "return_value_contracts::awaited_matches_pin::an_awaited_literal_matches_pin_on_an_async_owner_is_credited",
    "return_value_contracts::awaited_matches_pin::an_awaited_pin_on_a_literal_neither_version_returns_is_not_credited",
    "return_value_contracts::awaited_matches_pin::an_awaited_wildcard_matches_stays_weak",
    "return_value_contracts::awaited_matches_pin::the_synchronous_matches_pin_keeps_its_credit",
    "return_value_contracts::bitwise_or_return_pin::a_closure_tail_or_a_non_pinning_assertion_is_not_exposed",
    "return_value_contracts::bitwise_or_return_pin::an_exact_pin_on_the_owner_call_exposes_a_returned_bitwise_or",
    "return_value_contracts::concat_literal_return::literal_concat_return_and_forwarding",
    "return_value_contracts::concat_literal_return::opaque_and_shadowed_concat_remain_uncredited",
    "return_value_contracts::constant_tail_cfg_twin::a_cfg_attr_of_only_an_inline_hint_keeps_the_credit",
    "return_value_contracts::constant_tail_cfg_twin::a_cfg_attr_on_the_owner_is_not_credited",
    "return_value_contracts::constant_tail_cfg_twin::a_cfg_module_twin_is_not_credited",
    "return_value_contracts::constant_tail_cfg_twin::a_function_level_cfg_twin_is_not_credited",
    "return_value_contracts::constant_tail_cfg_twin::a_plain_integer_constant_tail_keeps_its_credit",
    "return_value_contracts::constant_tail_cfg_twin::a_same_named_function_on_another_path_keeps_the_credit",
    "return_value_contracts::constant_tail_cfg_twin::an_unparseable_declaring_file_withholds_the_credit",
    "return_value_contracts::constant_tail_cfg_twin::an_unrelated_cfg_test_module_keeps_the_credit",
    "return_value_contracts::constant_tail_cfg_twin::cfg_twin_gap_ids_survive_an_edit_above_and_stay_distinct",
    "return_value_contracts::constant_tail_cfg_twin::the_second_platform_twin_changing_is_not_credited",
    "return_value_contracts::constant_tail_propagation::exact_pin_on_a_constant_owner_tail_is_exposed",
    "return_value_contracts::constant_tail_propagation::weak_oracle_on_a_constant_owner_tail_keeps_its_gap",
    "return_value_contracts::early_return_scalar_literal_credit::a_respelt_tier_value_does_not_gain_credit",
    "return_value_contracts::early_return_scalar_literal_credit::a_computed_sibling_exit_is_credited_only_where_the_changed_exit_runs",
    "return_value_contracts::early_return_scalar_literal_credit::non_exact_assertion_is_not_credited",
    "return_value_contracts::early_return_scalar_literal_credit::parameter_sibling_exit_stays_fail_closed",
    "return_value_contracts::early_return_scalar_literal_credit::scalar_early_return_and_scalar_tail_beside_it_are_exposed",
    "return_value_contracts::early_return_scalar_literal_credit::a_second_source_of_the_same_literal_is_credited_only_where_the_exit_runs",
    "return_value_contracts::early_return_scalar_literal_credit::sibling_exit_pin_does_not_confirm_the_early_return_probe",
    "return_value_contracts::early_return_scalar_literal_credit::single_digit_early_return_literal_is_credited",
    "return_value_contracts::early_return_scalar_literal_credit::tier_literal_controls_never_borrow_observation",
    "return_value_contracts::guard_return_closed_pin::a_bound_result_compared_with_a_float_literal_reads_like_the_inline_call",
    "return_value_contracts::guard_return_closed_pin::a_call_beside_the_signed_minimum_keeps_its_pin",
    "return_value_contracts::guard_return_closed_pin::a_call_both_versions_panic_on_credits_no_pin",
    "return_value_contracts::guard_return_closed_pin::a_call_one_version_panics_on_credits_only_the_returned_value",
    "return_value_contracts::guard_return_closed_pin::a_diff_that_also_changes_the_guard_keeps_the_pin_unproven",
    "return_value_contracts::guard_return_closed_pin::a_file_that_may_rebind_an_integer_type_keeps_the_pin_unproven",
    "return_value_contracts::guard_return_closed_pin::a_file_that_rebinds_a_prelude_variant_keeps_the_pin_unproven",
    "return_value_contracts::guard_return_closed_pin::a_one_line_condition_and_arm_edit_credits_only_the_arm_pin",
    "return_value_contracts::guard_return_closed_pin::a_pin_on_the_variant_neither_version_returns_is_not_exposed",
    "return_value_contracts::guard_return_closed_pin::a_pin_that_cannot_tell_the_versions_apart_stays_below_exposed",
    "return_value_contracts::guard_return_closed_pin::a_single_line_owner_credits_only_a_reached_arm",
    "return_value_contracts::guard_return_closed_pin::a_tuple_owner_pin_of_a_value_neither_version_returns_is_not_exposed",
    "return_value_contracts::guard_return_closed_pin::an_assert_equality_on_a_tuple_projection_is_exposed_like_its_assert_eq_twin",
    "return_value_contracts::guard_return_closed_pin::an_assert_equality_on_a_tuple_projection_keeps_every_twin_refusal",
    "return_value_contracts::guard_return_closed_pin::an_exact_pin_on_a_changed_tail_branch_value_is_exposed_only_where_it_runs",
    "return_value_contracts::guard_return_closed_pin::an_exact_pin_whose_literal_takes_the_changed_guard_is_exposed",
    "return_value_contracts::guard_return_closed_pin::an_overflowing_call_credits_no_pin_neither_version_computes",
    "return_value_contracts::guard_return_closed_pin::an_overflowing_call_keeps_the_pin_of_a_value_a_version_returns",
    "return_value_contracts::guard_return_closed_pin::one_line_condition_and_arm_controls_keep_each_edit_and_other_arm_distinct",
    "return_value_contracts::guard_return_closed_pin::switching_arms_cannot_credit_the_arm_value_edit",
    "return_value_contracts::helper_computed_expected_owner_pin::helper_computed_expected_values_do_not_credit_the_owner_pin",
    "return_value_contracts::let_bound_lone_equality_pin::a_binding_named_again_in_the_message_arguments_still_pins",
    "return_value_contracts::let_bound_lone_equality_pin::a_let_bound_result_compared_by_a_lone_equality_pins_the_owner",
    "return_value_contracts::let_bound_lone_equality_pin::a_message_mention_lends_nothing_the_compared_operands_do_not",
    "return_value_contracts::let_bound_lone_equality_pin::an_equality_the_test_never_runs_stays_unrevealed",
    "return_value_contracts::let_bound_lone_equality_pin::refused_bindings_and_conditions_lend_no_lone_equality_pin",
    "return_value_contracts::lossy_post_operation_pin::a_pin_the_lossy_operation_hides_the_change_from_never_credits_exposed",
    "return_value_contracts::returned_comparison_boundary::a_bare_arm_after_a_nontrivial_earlier_result_still_binds_the_name",
    "return_value_contracts::returned_comparison_boundary::a_bare_boundary_assert_in_one_test_and_a_far_pin_in_another_do_not_expose_the_return",
    "return_value_contracts::returned_comparison_boundary::a_bare_call_with_no_placeable_owner_identity_reads_infection_unknown",
    "return_value_contracts::returned_comparison_boundary::a_boundary_input_and_a_whole_return_pin_in_one_test_keep_the_return_exposed",
    "return_value_contracts::returned_comparison_boundary::a_crate_qualified_owner_call_is_still_a_boundary_input",
    "return_value_contracts::returned_comparison_boundary::a_dependency_export_of_a_same_named_function_is_not_the_owner",
    "return_value_contracts::returned_comparison_boundary::a_far_pin_in_one_test_and_a_bare_boundary_call_in_another_do_not_expose_the_return",
    "return_value_contracts::returned_comparison_boundary::a_genuine_reexport_of_the_owner_still_supplies_the_boundary_input",
    "return_value_contracts::returned_comparison_boundary::a_match_binding_split_across_lines_makes_the_boundary_unresolved",
    "return_value_contracts::returned_comparison_boundary::a_multiline_tuple_or_array_binding_makes_the_boundary_unresolved",
    "return_value_contracts::returned_comparison_boundary::a_mut_parameter_with_a_receiver_call_reads_infection_unknown",
    "return_value_contracts::returned_comparison_boundary::a_mutated_parameter_does_not_take_the_intermediate_input",
    "return_value_contracts::returned_comparison_boundary::a_qualified_rival_call_is_not_a_boundary_input",
    "return_value_contracts::returned_comparison_boundary::a_qualified_rival_call_is_not_a_separating_input",
    "return_value_contracts::returned_comparison_boundary::a_quote_char_literal_without_a_rebinding_keeps_the_equality_credit",
    "return_value_contracts::returned_comparison_boundary::a_rebound_or_mutated_parameter_does_not_satisfy_the_equality_boundary",
    "return_value_contracts::returned_comparison_boundary::a_rebound_parameter_makes_the_predicate_boundary_unresolved_not_a_named_gap",
    "return_value_contracts::returned_comparison_boundary::a_reexport_outside_the_crate_roots_top_level_is_not_a_root_export",
    "return_value_contracts::returned_comparison_boundary::a_returned_compound_predicate_keeps_the_return_value_reading",
    "return_value_contracts::returned_comparison_boundary::a_shadowed_parameter_does_not_take_the_intermediate_input",
    "return_value_contracts::returned_comparison_boundary::a_visible_boundary_input_keeps_the_operator_change_exposed",
    "return_value_contracts::returned_comparison_boundary::an_equality_literal_move_is_separated_only_by_an_input_equal_to_one_literal",
    "return_value_contracts::returned_comparison_boundary::an_explicit_owner_export_beats_a_dependency_glob",
    "return_value_contracts::returned_comparison_boundary::an_explicit_return_followed_by_a_tab_is_read_at_its_boundary",
    "return_value_contracts::returned_comparison_boundary::an_explicit_return_is_read_at_its_boundary_like_the_tail_form",
    "return_value_contracts::returned_comparison_boundary::an_explicit_return_of_a_compound_value_keeps_the_return_value_reading",
    "return_value_contracts::returned_comparison_boundary::an_explicit_return_operator_change_keeps_the_return_value_reading",
    "return_value_contracts::returned_comparison_boundary::an_explicit_return_with_a_boundary_input_stays_exposed",
    "return_value_contracts::returned_comparison_boundary::an_import_bound_owner_crate_path_is_still_a_boundary_input",
    "return_value_contracts::returned_comparison_boundary::an_inline_unit_test_bare_call_is_still_a_boundary_input",
    "return_value_contracts::returned_comparison_boundary::an_input_at_the_changed_boundary_keeps_the_returned_comparison_exposed",
    "return_value_contracts::returned_comparison_boundary::an_input_outside_the_moved_range_keeps_the_multi_value_threshold_gap",
    "return_value_contracts::returned_comparison_boundary::an_integration_test_crate_relative_rival_import_is_not_a_boundary_input",
    "return_value_contracts::returned_comparison_boundary::an_intermediate_input_separates_a_multi_value_explicit_return_threshold_move",
    "return_value_contracts::returned_comparison_boundary::an_intermediate_input_separates_a_multi_value_tail_threshold_move",
    "return_value_contracts::returned_comparison_boundary::an_operator_change_keeps_the_return_value_reading",
    "return_value_contracts::returned_comparison_boundary::an_unrelated_differently_named_local_keeps_the_intermediate_input_credit",
    "return_value_contracts::returned_comparison_boundary::an_unrelated_local_keeps_the_equality_boundary_credit",
    "return_value_contracts::returned_comparison_boundary::bare_boolean_pin_pairs_only_the_reachable_comparison",
    "return_value_contracts::returned_comparison_boundary::bare_import_call_values_require_the_owner_identity",
    "return_value_contracts::returned_comparison_boundary::compound_return_masks_are_not_exposed",
    "return_value_contracts::returned_comparison_boundary::compound_return_unmasked_boundary_keeps_the_baseline_reading",
    "return_value_contracts::returned_comparison_boundary::compound_return_with_unknown_gate_does_not_claim_propagation",
    "return_value_contracts::returned_comparison_boundary::compound_string_return_pairs_the_reachable_qualified_call",
    "return_value_contracts::returned_comparison_boundary::computed_associated_and_method_calls_do_not_name_the_free_owner",
    "return_value_contracts::returned_comparison_boundary::computed_call_values_use_the_same_owner_identity",
    "return_value_contracts::returned_comparison_boundary::computed_local_boundary_and_unseen_input_delegate_unknown",
    "return_value_contracts::returned_comparison_boundary::far_only_inputs_keep_the_multi_value_threshold_gap",
    "return_value_contracts::returned_comparison_boundary::guard_operators_ranges_and_struct_patterns_still_bind_the_name",
    "return_value_contracts::returned_comparison_boundary::inputs_far_from_the_threshold_do_not_expose_the_returned_comparison",
    "return_value_contracts::returned_comparison_boundary::local_callable_bindings_cannot_supply_imported_owner_inputs",
    "return_value_contracts::returned_comparison_boundary::masked_boundary_is_not_rescued_by_an_unmasked_non_boundary_call",
    "return_value_contracts::returned_comparison_boundary::nested_use_groups_keep_the_owner_leaf",
    "return_value_contracts::returned_comparison_boundary::nested_use_groups_preserve_cfg_refusals",
    "return_value_contracts::returned_comparison_boundary::nested_use_groups_preserve_dependency_and_rename_refusals",
    "return_value_contracts::returned_comparison_boundary::pattern_and_loop_rebindings_of_the_parameter_keep_the_gap",
    "return_value_contracts::returned_comparison_boundary::returned_matches_keep_their_existing_infection_reading",
    "return_value_contracts::returned_comparison_boundary::unobserved_discriminating_call_does_not_borrow_another_calls_oracle",
    "return_value_contracts::returned_comparison_boundary::unseen_inputs_do_not_expose_the_returned_comparison",
    "return_value_contracts::returned_comparison_boundary::workspace_sibling_call_values_require_the_owner_identity",
    "return_value_contracts::returned_comparison_boundary::workspace_sibling_local_calls_require_the_owner_identity",
    "return_value_contracts::unary_tail_return_pin::a_bare_call_reads_reachable_unrevealed",
    "return_value_contracts::unary_tail_return_pin::a_call_that_may_never_run_is_not_reachable_unrevealed",
    "return_value_contracts::unary_tail_return_pin::a_cfg_gate_on_the_owner_reexport_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::a_cfg_gated_include_twin_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::a_cfg_gated_module_declaration_twin_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::a_cfg_gated_reexport_twin_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::a_cfg_swapped_same_name_function_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::a_cfg_test_twin_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::a_deferred_operand_macro_text_or_call_after_divergence_is_not_reachable_unrevealed",
    "return_value_contracts::unary_tail_return_pin::a_float_tail_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::a_macro_emitted_module_twin_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::a_pin_where_minus_and_plain_agree_is_weakly_exposed",
    "return_value_contracts::unary_tail_return_pin::a_renamed_enclosing_module_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::a_same_name_function_swapped_between_modules_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::a_swapped_module_path_attribute_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::an_ancestor_cfg_swap_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::an_attribute_inside_the_owner_body_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::an_exact_pin_exposes_a_deleted_or_added_negation",
    "return_value_contracts::unary_tail_return_pin::an_exact_pin_where_the_versions_differ_exposes_a_deleted_or_added_minus",
    "return_value_contracts::unary_tail_return_pin::an_old_owner_with_more_than_the_replaced_line_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::an_owner_file_reached_only_through_include_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::an_unfolded_argument_holding_zero_is_not_exposed",
    "return_value_contracts::unary_tail_return_pin::body_local_variant_items_keep_a_running_unary_tail_call_reached",
    "return_value_contracts::unary_tail_return_pin::ungated_or_unrelated_reexports_keep_their_credit",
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
    expected.push("return_value_contracts::inventory::native_inventory_matches_baseline");
    expected.sort_unstable();
    assert_eq!(native_cases(false)?, expected);
    assert_eq!(native_cases(true)?, Vec::<String>::new());
    Ok(())
}
