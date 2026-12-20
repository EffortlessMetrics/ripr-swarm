//! Per-fixture inventory of Python repair cards by oracle alignment (#18468).
//!
//! `python_repair_card_corpus_pins_alignment_inventory` requires every
//! `fixtures/python*` fixture whose `expected/check.json` carries a Python
//! repair card to have exactly one row here per alignment category, with the
//! number of cards in that category. A card that appears, disappears or
//! changes category therefore changes a reviewed row for its own fixture.
//!
//! Keep the rows sorted by fixture name, then category. A pull request that
//! adds or changes a fixture edits only that fixture's row, so two pull
//! requests touch the same lines only when their rows sort next to each other.
//! The reason a fixture carries its card lives in that fixture's `SPEC.md`.

use self::RepairCardAlignment::{
    ChangedSinkToken, Direct, DirectThroughModule, FamilySelection, NoStrongOracle, Orthogonal,
};

/// Alignment category of one Python repair card in the corpus inventory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum RepairCardAlignment {
    /// A strong oracle observes the changed sink by token, but the boundary
    /// gate found no call that places the changed input (#19864). The ledger
    /// has no delegatable route for this pair. Never delegated.
    ChangedSinkToken,
    /// A strong oracle observes the changed owner by name or on a bound
    /// receiver. Packet-eligible.
    Direct,
    /// A strong oracle observes the owner call through its module
    /// (`import src.lib`). The ledger has no delegatable route for this pair,
    /// so the card stays out of agent packets (#16973).
    DirectThroughModule,
    /// `no_family_relevant_assertion` or an `unknown`
    /// `other_behavior_assertion_passed_over` card. Never delegated.
    FamilySelection,
    /// `unknown` alignment with `no_strong_oracle`. Packet-eligible.
    NoStrongOracle,
    /// A strong oracle observes a different sink, or another behavior's
    /// assertion was passed over. Never delegated.
    Orthogonal,
}

/// `(fixture directory, alignment category, number of cards)`.
pub(super) const PYTHON_REPAIR_CARD_INVENTORY: &[(&str, RepairCardAlignment, usize)] = &[
    (
        "python_adversarial_attribute_sink_other_receiver",
        Orthogonal,
        1,
    ),
    (
        "python_adversarial_attribute_sink_same_value_other_receiver",
        Orthogonal,
        1,
    ),
    ("python_adversarial_default_value_overridden", Direct, 1),
    ("python_adversarial_dict_field_sibling_key", Orthogonal, 1),
    (
        "python_adversarial_error_path_untaken_branch",
        FamilySelection,
        1,
    ),
    (
        "python_adversarial_fstring_length_invariant_aggregate",
        Orthogonal,
        1,
    ),
    (
        "python_adversarial_list_element_sibling_index",
        Orthogonal,
        1,
    ),
    (
        "python_adversarial_method_owner_imported_unbound_receiver",
        Orthogonal,
        1,
    ),
    ("python_adversarial_mock_call_not_value", NoStrongOracle, 1),
    (
        "python_adversarial_operator_delta_input_operand",
        Orthogonal,
        1,
    ),
    (
        "python_adversarial_replaced_block_non_delta_operand",
        Orthogonal,
        1,
    ),
    ("python_adversarial_same_method_other_class", Orthogonal, 1),
    ("python_api_json_field_repair_gap", NoStrongOracle, 1),
    ("python_api_route_decorator_repair_gap", NoStrongOracle, 1),
    ("python_argparse_output_repair_gap", NoStrongOracle, 1),
    ("python_base_exception_sibling_message", Direct, 1),
    ("python_bool_method_non_bool_weak", NoStrongOracle, 1),
    (
        "python_bool_method_unsettled_receiver_weak",
        NoStrongOracle,
        5,
    ),
    (
        "python_bound_receiver_replaced_method_no_exposed_credit",
        Orthogonal,
        1,
    ),
    ("python_boundary_discarded_call_weakly_exposed", Direct, 1),
    ("python_boundary_float_coercion", Direct, 1),
    ("python_boundary_gap", NoStrongOracle, 1),
    ("python_boundary_setup_side_unrelated_control", Direct, 1),
    ("python_caplog_alias_in_literal", FamilySelection, 1),
    (
        "python_class_attr_foreign_reader_no_credit",
        FamilySelection,
        1,
    ),
    ("python_class_attr_text_unobserved", Direct, 1),
    ("python_class_attr_text_unrelated_operand", Direct, 1),
    (
        "python_class_attr_value_same_file_base_weakly_exposed",
        Direct,
        1,
    ),
    ("python_class_attr_value_unread_weakly_exposed", Direct, 1),
    ("python_class_flag_early_return_weak", NoStrongOracle, 1),
    ("python_class_method_owner", NoStrongOracle, 1),
    ("python_cli_output_repair_gap", NoStrongOracle, 1),
    ("python_coarse_residue", Orthogonal, 1),
    ("python_coarse_sign", Orthogonal, 1),
    ("python_coarse_text_length", Orthogonal, 1),
    ("python_collapsing_wrapper_sorted_reorder", Orthogonal, 1),
    ("python_connective_swap_no_exposed_credit", Direct, 1),
    ("python_constant_arithmetic_no_exposed_credit", Direct, 1),
    (
        "python_constant_arithmetic_qualified_import_no_exposed_credit",
        DirectThroughModule,
        1,
    ),
    (
        "python_constructor_empty_base_off_boundary",
        ChangedSinkToken,
        1,
    ),
    (
        "python_constructor_raise_argument_call_no_credit",
        Orthogonal,
        1,
    ),
    (
        "python_constructor_raise_async_post_init_no_credit",
        Orthogonal,
        1,
    ),
    (
        "python_constructor_raise_generator_post_init_no_credit",
        Orthogonal,
        1,
    ),
    (
        "python_constructor_raise_preceding_statement_no_credit",
        Orthogonal,
        1,
    ),
    (
        "python_constructor_raise_shadowed_dataclass_no_credit",
        Orthogonal,
        1,
    ),
    (
        "python_constructor_raise_sibling_assertion_no_credit",
        Orthogonal,
        1,
    ),
    ("python_cross_test_import_alias", Orthogonal, 1),
    ("python_dead_branch_boundary_row", Direct, 1),
    ("python_dict_field_repair_gap", NoStrongOracle, 1),
    (
        "python_django_simple_test_case_agreeing_input_weak",
        Direct,
        1,
    ),
    ("python_dropped_next_default", Direct, 1),
    ("python_dropped_next_default_tee_mismatch", Direct, 1),
    ("python_effect_order_guarded_before_call", Orthogonal, 1),
    ("python_effect_order_module_before_call", Orthogonal, 1),
    ("python_else_arm_no_exposed_credit", Direct, 1),
    ("python_empty_sink_unrelated_short_function", Orthogonal, 1),
    (
        "python_error_message_repair_skips_uncatchable_class_test",
        FamilySelection,
        1,
    ),
    (
        "python_error_message_repair_targets_exception_test",
        FamilySelection,
        1,
    ),
    (
        "python_exception_dotted_module_no_credit",
        NoStrongOracle,
        1,
    ),
    (
        "python_exception_framework_shadow_no_credit",
        NoStrongOracle,
        1,
    ),
    ("python_exit_above_guard_weakly_exposed", Direct, 1),
    (
        "python_expected_any_import_alias_weakly_exposed",
        NoStrongOracle,
        1,
    ),
    ("python_expected_any_only_weakly_exposed", NoStrongOracle, 1),
    ("python_factor_reorder", Direct, 4),
    ("python_factor_reorder_rebound", Direct, 1),
    ("python_fallthrough_return_early_exit", Direct, 1),
    (
        "python_family_selection_passed_over_card",
        FamilySelection,
        1,
    ),
    (
        "python_foreign_receiver_boundary_witness",
        FamilySelection,
        1,
    ),
    ("python_forwarded_param_dropped", Direct, 1),
    (
        "python_fstring_message_pin_no_exposed_credit",
        FamilySelection,
        1,
    ),
    (
        "python_fstring_sibling_raise_message_no_credit",
        FamilySelection,
        1,
    ),
    (
        "python_functools_memoization_not_indirection",
        NoStrongOracle,
        1,
    ),
    ("python_get_fallback_no_exposed_credit", Direct, 1),
    ("python_guard_body_loop_input", Direct, 1),
    (
        "python_guard_integer_expression_below_weakly_exposed",
        Direct,
        1,
    ),
    ("python_guarded_field_value_untaken", Direct, 1),
    (
        "python_guarded_statement_unreached_arm_no_exposed_credit",
        Direct,
        1,
    ),
    ("python_guarded_write_alias_overwrite", Orthogonal, 1),
    ("python_guarded_write_call_overwrite", Orthogonal, 1),
    ("python_guarded_write_escape", Orthogonal, 1),
    ("python_guarded_write_escaped_literal", Orthogonal, 1),
    ("python_guarded_write_formfeed_else", Orthogonal, 1),
    ("python_guarded_write_fstring_escape", Orthogonal, 1),
    ("python_guarded_write_loop_overwrite", Orthogonal, 1),
    ("python_guarded_write_mixed_numeric", Orthogonal, 1),
    ("python_guarded_write_mixed_targets", Orthogonal, 1),
    ("python_guarded_write_owner_overwrite", Orthogonal, 1),
    ("python_guarded_write_parameter_rebound", Orthogonal, 1),
    ("python_guarded_write_receiver_rebound", Orthogonal, 1),
    ("python_guarded_write_same_line_mask", Orthogonal, 1),
    ("python_guarded_write_unicode_rebound", Orthogonal, 1),
    (
        "python_imported_builtin_alias_raise_match",
        FamilySelection,
        1,
    ),
    ("python_installed_package_path_rival_weak", Orthogonal, 1),
    (
        "python_isinstance_guard_container_input_no_exposed_credit",
        Direct,
        1,
    ),
    ("python_len_guard_unentered_weakly_exposed", Direct, 1),
    ("python_len_local_boundary_repair_gap", Direct, 1),
    (
        "python_literal_value_inside_longer_number",
        NoStrongOracle,
        1,
    ),
    ("python_local_callable_binding", NoStrongOracle, 1),
    ("python_local_owner_stand_ins", Orthogonal, 1),
    ("python_local_receiver_other_branch_weak", Direct, 1),
    ("python_match_or_missing_alternative", Direct, 1),
    ("python_match_or_mixed_sequence", Direct, 1),
    ("python_membership_computed_operand", Direct, 1),
    (
        "python_membership_constant_absent_weakly_exposed",
        Direct,
        1,
    ),
    ("python_membership_removed_member", Direct, 1),
    ("python_message_pin_local_no_exposed_credit", Direct, 1),
    ("python_message_pin_no_exposed_credit", Direct, 1),
    ("python_method_owner", NoStrongOracle, 1),
    (
        "python_method_owner_same_named_class_other_module_weak",
        Orthogonal,
        1,
    ),
    (
        "python_method_result_local_attribute_key_weak",
        Orthogonal,
        1,
    ),
    (
        "python_method_result_local_decimal_key_sibling_weak",
        Orthogonal,
        1,
    ),
    (
        "python_method_result_local_duplicate_key_weak",
        Orthogonal,
        1,
    ),
    ("python_method_result_local_hex_key_weak", Orthogonal, 1),
    (
        "python_method_result_local_nested_member_sibling_weak",
        Orthogonal,
        1,
    ),
    (
        "python_method_result_local_nested_sibling_key_weak",
        Orthogonal,
        1,
    ),
    (
        "python_method_result_local_overwritten_branch_weak",
        Orthogonal,
        1,
    ),
    (
        "python_method_result_value_insensitive_input_no_exposed_credit",
        Orthogonal,
        1,
    ),
    ("python_mock_interaction_shape", NoStrongOracle, 1),
    ("python_model_field_repair_gap", NoStrongOracle, 1),
    (
        "python_module_container_record_unread_no_exposed_credit",
        Direct,
        1,
    ),
    ("python_multiline_literal_sibling_read", Orthogonal, 1),
    ("python_named_constant_boundary_repair_gap", Direct, 1),
    ("python_nested_result_discarded", Direct, 1),
    ("python_no_config_repair_gap", NoStrongOracle, 1),
    ("python_or_guard_unentered_weakly_exposed", Direct, 1),
    ("python_parametrize_basic", NoStrongOracle, 1),
    ("python_parametrize_tuple_unpack", Direct, 1),
    ("python_parametrized_boundary_repair_gap", NoStrongOracle, 1),
    ("python_parent_collected_test_shadow", Orthogonal, 1),
    ("python_positional_only_marker_no_exposed_credit", Direct, 1),
    ("python_property_membership_getter", NoStrongOracle, 1),
    (
        "python_protocol_entry_both_sides_relational",
        NoStrongOracle,
        1,
    ),
    (
        "python_public_container_record_unread_no_exposed_credit",
        Direct,
        1,
    ),
    ("python_pytest_raises", NoStrongOracle, 1),
    (
        "python_raise_line_argument_call_no_credit",
        FamilySelection,
        1,
    ),
    (
        "python_raises_bare_owner_outside_body_no_credit",
        Orthogonal,
        1,
    ),
    ("python_ranking_noise_control", NoStrongOracle, 1),
    ("python_recorded_container_assert_message", Direct, 1),
    ("python_recorded_container_size_only_reader", Direct, 1),
    ("python_related_test_changed_parameter_keyword", Direct, 1),
    ("python_return_comparison_boundary", Direct, 1),
    ("python_rewrite_shifted_bound", Direct, 1),
    ("python_round_digits_no_exposed_credit", Direct, 1),
    ("python_route_response_adjacent_list_tokens", Orthogonal, 1),
    ("python_route_response_compact_loop", Orthogonal, 1),
    ("python_route_response_docs_route", Orthogonal, 1),
    ("python_route_response_duplicate_old_key", Orthogonal, 1),
    ("python_route_response_equivalent_number", Orthogonal, 1),
    ("python_route_response_float_floor_division", Orthogonal, 1),
    ("python_route_response_json_patch", Orthogonal, 1),
    ("python_route_response_list_subscript", Orthogonal, 1),
    ("python_route_response_parenthesized_alias", Orthogonal, 1),
    ("python_route_response_replaced_content", Orthogonal, 1),
    ("python_route_response_shadowed_dict", Orthogonal, 1),
    ("python_route_response_sibling", Orthogonal, 1),
    ("python_route_response_tuple_dict", Orthogonal, 1),
    ("python_route_response_unpacked_options", Orthogonal, 1),
    ("python_same_line_duplicate_collapse", NoStrongOracle, 1),
    ("python_same_stem_sibling_owner_not_related", Direct, 1),
    (
        "python_self_container_record_unread_no_exposed_credit",
        Direct,
        1,
    ),
    (
        "python_sibling_raise_message_pattern_no_credit",
        FamilySelection,
        1,
    ),
    ("python_slice_comparison_no_witness", Direct, 1),
    ("python_sort_direction_no_exposed_credit", Direct, 1),
    ("python_src_layout_package_import", Direct, 1),
    ("python_src_layout_repair_gap", NoStrongOracle, 1),
    ("python_star_import_rival_binding", Orthogonal, 1),
    (
        "python_string_transform_far_input_no_exposed_credit",
        Direct,
        1,
    ),
    ("python_strip_side_no_exposed_credit", Direct, 1),
    ("python_swallowed_assert", FamilySelection, 2),
    ("python_swallowed_assert", NoStrongOracle, 1),
    ("python_test_placement_verify", NoStrongOracle, 2),
    ("python_truthiness_swap_no_exposed_credit", Direct, 1),
    ("python_try_handler_unentered_weakly_exposed", Direct, 1),
    (
        "python_uncredited_bool_assert_off_boundary",
        NoStrongOracle,
        1,
    ),
    (
        "python_unittest_assert_true_overridden_in_class_weak",
        NoStrongOracle,
        1,
    ),
    ("python_unittest_basic", NoStrongOracle, 1),
    ("python_unittest_mixin_file_off_boundary_weak", Direct, 1),
    ("python_unittest_oracle_shapes", NoStrongOracle, 1),
    (
        "python_unittest_patched_class_receivers_weak",
        NoStrongOracle,
        1,
    ),
    ("python_unreached_get_default", Direct, 1),
    ("python_unreached_get_default_unused_helper", Direct, 1),
    ("python_unreached_match_arm", Direct, 1),
    ("python_while_counter_past_bound", Direct, 1),
    ("python_wrong_receiver_assertion", Orthogonal, 1),
];
