mod absorbing_tail;
mod activation;
mod agreeing_sides;
pub(in crate::analysis) use agreeing_sides::{SIDES_AGREE_AT_THE_LIMIT, sides_agree_at_the_limit};
mod argument_fold;
mod arm_selection;
mod binding_return_flow;
mod boundary_pairing;
mod builder_override;
pub(in crate::analysis) mod byte_peek;
mod call_identity;
mod caller_loop_selector;
mod changed_span;
mod const_flow;
mod constant_tail_change;
#[cfg(test)]
mod import_redirect_reach_tests;
pub(in crate::analysis) use constant_tail_change::{
    ConstantTailChange, DeletedGuardAgreement, base_side_may_rebind_trusted_macros,
    constant_tail_change, deleted_guard_agreement, distinct_local_unit_variants,
    is_equal_constant_respelling, whole_body_unit_variant_tail,
};
#[cfg(feature = "lang-rust")]
mod removed_call;
#[cfg(feature = "lang-rust")]
pub(in crate::analysis) use removed_call::name_test_calling_removed_function;
mod tier_flow;
#[cfg(feature = "lang-rust")]
pub(in crate::analysis) use tier_flow::{TierFlow, evaluate_tier_flow};
#[cfg(feature = "lang-rust")]
mod arm_value_flow;
#[cfg(feature = "lang-rust")]
pub(in crate::analysis) use arm_value_flow::{ArmValueFlow, evaluate_arm_value_flow};
mod compile_time_guard;
mod const_readers;
mod context;
pub(in crate::analysis) mod custom_eq;
mod decision;
mod derived_value;
mod diff_touched;
mod discarded_owner_value;
mod display_text_flow;
mod from_str_flow;
pub(in crate::analysis) use display_text_flow::{DisplayTextFlow, evaluate_display_text_flow};
pub(in crate::analysis) mod disjunction_boundary;
pub(in crate::analysis) use disjunction_boundary::{
    refine_changed_guard, seam_boundary_no_call_decides,
};
pub(in crate::analysis) use from_str_flow::{FromStrFlow, evaluate_from_str_flow};
pub(in crate::analysis) mod drafted_boundary;
mod effect_carrier;
mod element_field_pin;
pub(in crate::analysis) mod equality_twin;
mod field_reach;
mod field_read_tail;
mod flow;
pub(in crate::analysis) use flow::inline_tail_if_has_arm;
#[cfg(test)]
pub(in crate::analysis) use flow::local_flow_sinks;
mod framework_oracle;
mod gap_admission;
mod gated_doctest;
mod generic_dispatch;
#[cfg(test)]
mod issue_21935_tests;
pub(in crate::analysis) use generic_dispatch::GenericDispatchReach;
mod equal_length_text;
pub(in crate::analysis) use equal_length_text::compares_an_unmoved_length;
mod helper_transfer;
mod hop_polling;
mod implicit_effect;
pub(in crate::analysis) use implicit_effect::{
    ImplicitExpansionContext, ImplicitExpansionMemo, assertion_observes_scope_end,
    destructor_credit_established,
};
mod facade_reach;
mod implicit_call;
mod indirect_owner;
mod judged_uses;
mod sealed_assertion;
mod unmoved_argument;
mod unowned_literal;
mod untouched_part_read;
pub(in crate::analysis) use unowned_literal::withhold_unowned_literal_gap;
pub(in crate::analysis) use untouched_part_read::{ReturnedParts, unread_changed_field};

// Equalities the diff itself lets hold on both versions (#21140, #20444).
pub(in crate::analysis) use judged_uses::every_use_is_judged;
pub(in crate::analysis) use sealed_assertion::compares_only_the_tests_own_values;
pub(in crate::analysis) use unmoved_argument::CleanedArgument;

mod infection;
mod literal_assertion;
pub(in crate::analysis) use literal_assertion::{
    asserts_only_dropped_literals, compares_fresh_field_projection,
};
mod inserted_guard_return;
mod literal_condition;
mod literal_length_boundary;
mod macro_item_names;
mod mask_pin;
mod match_transfer;
mod nested_record_read;
mod old_value_returned;
mod operand_pin;
mod other_receiver_method;
mod out_parameter;
mod owner_baseline;
mod owner_pin;
mod owner_prelude;
mod owner_shape;
mod owner_value;
mod owner_value_sink;
mod panic_guard;
mod panic_text_change;
mod pinned_shape;
mod poll_helper;
mod propagation_witness;
mod reach;
mod receiver_state;
mod receiver_unestablished;
mod refusal_miss;
mod related_tests;
#[cfg(test)]
pub(in crate::analysis) use related_tests::find_related_tests;
mod removed_owner_lines;
mod returned_equality;
mod reveal;
mod self_copy_comparison;
mod shared_owner_value;
mod tolerance_macro;
pub(in crate::analysis) use activation::MovedConstant;
pub(in crate::analysis) use activation::further_method_call_rows;
pub(in crate::analysis) use self_copy_comparison::SelfCopyComparisonAuthority;
pub(in crate::analysis) use shared_owner_value::both_sides_read_one_owner_value;
pub(in crate::analysis) use skipped_error_return::SkippedErrorReturn;
mod scanner_transfer;
mod skipped_error_return;
mod slice_boundary;
mod slice_counter_boundary;
#[cfg(test)]
mod stop_reason_contract;
mod targeted_calls;
mod text;
mod text_boundary;
mod transitive_reach;
mod unary_tail;
mod uncalled_chain;
mod unpolled_future;
mod untouched_comparison;
pub(in crate::analysis) use untouched_comparison::ChangedWrite;
#[cfg(test)]
mod early_exit_format_literal_brace_tests;
mod value_transfer;
mod variant_field_pattern;
mod wrapped_tail;
mod written_field_read;

pub(in crate::analysis) use absorbing_tail::absorbing_tail_sink;
pub(in crate::analysis) use activation::assertion_call_leaves_before_line;
pub(in crate::analysis) use activation::clamp_boundary_probe;
pub(in crate::analysis) use activation::drop_receivers_built_by_changed_code;
pub(in crate::analysis) use activation::prime_rebound_scans;
#[cfg(feature = "lang-python")]
pub(in crate::analysis) use activation::sort_value_facts;
use activation::{
    LineGate, file_rebinds_crate_name, file_renames_extern_crate, is_falls_through_macro_name,
    owner_call_surely_reaches_line, owner_invoked_macros, owner_line_gate, owner_module_binding,
    owner_result_comes_from_line,
};
pub(in crate::analysis) use activation::{
    LocalBoundary, MovedThreshold, TestValueFacts, UnselectedArm, activation_and_boundary_input,
    assigned_field_gap_is_placed, assigned_field_is_unread, assigned_field_of,
    assigned_field_read_confirms, assigned_field_seed_is_visible, assigned_field_weak_read_start,
    call_parameter_names, case_table_budget_exhausted, case_table_budget_reason,
    chain_row_transfer_stop, changed_comparison_conjunct, comparison_operands,
    computed_input_parameters, function_parameters as whole_signature_parameters,
    guarded_boundary_argument_on_boundary, guarded_boundary_argument_resolved,
    guarded_boundary_row_reaches, literal_operand_value, local_boundary, macro_names_rebound,
    macro_names_rebound_for, moved_threshold_boundary_probe, owner_plain_written_value,
    owner_receiver_borrow, owner_writes_field_only_at_probe, predicate_line_bool_guards,
    pushed_collection_compared_whole, pushed_literal_path, reached_test_views, reached_view_of,
    repo_seam_arm_direct_selections, repo_seam_arm_selected, repo_seam_enclosing_arms_selected,
    repo_seam_enclosing_if_unentered, repo_seam_owner_named_by_a_test, repo_seam_unselected_arm,
    returned_comparison_view, returns_ordering_comparison, signature_parameters,
    test_binds_owner_type,
};
pub(crate) use activation::{MovedLimitValues, moved_limit_values};
pub(in crate::analysis) use activation::{
    UnreadItems, missing_guard_entry_discriminator, mounts_path_module,
    owner_named_outside_related_tests, tests_may_reach_owner_unread, unread_expansion_looked_past,
};
pub(in crate::analysis) use arm_selection::match_layout::read_layout;
pub(in crate::analysis) use arm_selection::{
    ArmSelector, arm_pattern_unchanged, computed_arm_input, error_path_selector_probe,
    match_arm_selection_witness_linkage, match_arm_selection_witness_schema_version,
    oracle_pins_owner_result, removed_exit_guard, shared_result_variants,
    unresolved_parameter_field_selector,
};
pub(in crate::analysis) use binding_return_flow::{
    BindingReturnFlow, TupleFlowContext, binding_return_assertion_runs,
    evaluate_binding_return_flow, same_file_binding_helpers, same_file_functions_named,
};

pub(in crate::analysis) use activation::{are_one_literal, are_two_literals};
pub(in crate::analysis) use argument_fold::constant_of_owner;

pub(in crate::analysis) use boundary_pairing::{
    WrapperEntryPairing, adaptor_tail_return_pairing_probe, assertion_is_discriminating,
    every_owner_call_casts_an_argument, has_same_test_boundary_oracle_pairing,
    moved_constant_oracle_pairs, observed_owner_call_rows_on_line,
    same_test_pairing_missing_summary, threshold_move_oracle_pairs, unpaired_return_gate,
    wrapper_return_boundary_pinned,
};
pub(in crate::analysis) use builder_override::{
    constructor_starts_empty, function_returns_value, getter_plainly_reads,
    getter_plainly_reads_key, method_cannot_store, owner_touches_field_only_at, parameter_rebound,
    setter_plainly_writes,
};
pub(in crate::analysis) use call_identity::path_qualified_call_types;
pub(in crate::analysis) use call_identity::{
    CallIdentityMemos, CallTarget, OwnerCallIdentity, SpelledPathIdentities, TestFileRootBinding,
    bare_owner_call_settles_on_owner, bound_free_owner_calls, calls_only_a_module_function,
    gap_caller_reaches_owner, integration_test_root, owner_or_solo_call_identity,
    prime_call_identity_shapes, qualified_owner_calls_resolve, root_library_item_module_path,
    shared_owner_call_identity, test_body_glob_overrides_file_root_fn_rival,
    test_call_settles_on_owner, test_calls_only_a_local_binding,
    test_calls_only_a_local_value_item, test_calls_only_a_renamed_other_function,
    test_calls_only_through_local_rival_module, text_calls_owner,
};
pub(in crate::analysis) use caller_loop_selector::withhold_caller_loop_selector_gap;
pub(in crate::analysis) use compile_time_guard::constrained_by_compile_time_assertion;
pub(in crate::analysis) use const_flow::{
    ChangedConsts, ConstFlow, TestRules, associated_const_binding, const_items_are_plain,
    const_value_changes, evaluate_const_flow, mentions_call, module_scopes, readers_are_unedited,
    shares_module_scope, test_calls_the_readers, test_declares_its_own,
};
pub(in crate::analysis) use const_readers::{const_reader_returns, same_file_const_readers};
pub(in crate::analysis) use context::{ProbeContext, owner_import_crate_names};
pub(in crate::analysis) use decision::{
    WRAPPER_ERROR_BINDING_NEXT_STEP, asserted_error_next_step, bool_owner_exact_result_next_step,
    carry_enclosing_unsafe_obligation, classify, confidence_score, ensure_unknown_stop_reason,
    error_path_step_for_listed_tests, exact_oracle_gap_next_step, is_unsafe_obligation,
    missing_evidence, recommended_next_step, recommended_next_step_with_boundary,
    self_comparison_next_step, stop_reasons,
};
pub(in crate::analysis) use diff_touched::{ChangedLineCounts, DiffTouchedTests};
pub(in crate::analysis) use effect_carrier::{
    EffectObservation, EffectStateCarrier, call_name_changes_state,
};
pub(in crate::analysis) use element_field_pin::{
    drop_is_plain, drop_is_plain_in_closed_sources, observes_returned_element_field,
    returned_array_construction_plain, workspace_has_uncapitalised_non_plain_drop,
    workspace_has_visible_non_plain_drop,
};
pub(in crate::analysis) use facade_reach::{
    FacadeReachWitness, RUST_FACADE_REACH_MESSAGE, facade_reach_limitation_detail_lines,
    facade_reach_witness, facade_reach_witness_pointer,
};
pub(in crate::analysis) use field_reach::{
    FieldTable, mentions_in, owner_name_mentions, test_can_name_field,
};
pub(in crate::analysis) use field_read_tail::{
    FieldReadTail, added_field_read_tail, adds_owner, has_namesake,
};
pub(in crate::analysis) use flow::{
    changed_returned_variant, diff_flow_sinks, owner_returned_error_variant,
    predicate_branch_side_effect_only_in_body, predicate_line_arms_all_agree,
    propagation_evidence_with_witness, returned_tuple_holding_predicate,
    returned_variant_compares_leniently, returns_bare_name_tail, same_line_arm_result_in,
};

pub(in crate::analysis) use owner_pin::declared_variants_compare_by_value;
pub(in crate::analysis) use returned_equality::derived_equality_tells_variants_apart;

pub(in crate::analysis) use framework_oracle::{
    insta_field_snapshot_limitation, withhold_framework_oracle_gap,
};
pub(in crate::analysis) use gap_admission::{
    CALL_BUDGET_SATURATED, DEBUG_ASSERT_EQ_PIN_PREFIX, MIXED_REFUSAL_IS_ANALYZER_LIMIT,
    REFUSALS_ARE_ANALYZER_LIMITS, assertion_confirms_captured_log_exact_membership, is_ignored,
    should_panic_tests_deciding_changed_panic, withhold_call_budget_gap,
    withhold_debug_assertion_gap, withhold_log_capture_gap, withhold_mixed_refusal_gap,
    withhold_should_panic_gap, withhold_unsupported_gap,
};
#[cfg(feature = "lang-typescript")]
pub(in crate::analysis) use gap_admission::{
    withhold_read_limited_workspace_gap, withhold_truncated_discovery_gap,
};
pub(in crate::analysis) use gated_doctest::withhold_gated_doctest_gap;
pub(in crate::analysis) use helper_transfer::ChangedRustFiles;
pub(in crate::analysis) use helper_transfer::receivers_are_entry_type;
#[cfg(test)]
pub(in crate::analysis) use helper_transfer::resolve_chain;
pub(in crate::analysis) use helper_transfer::{
    FieldProjectionReceipt, HELPER_RESULT_NOT_FORWARDED, HelperChain, LinkReading, ReturnedLedger,
    ambiguous_helper_entry_called_by_tests_of, callee_is_unique, chain_entry_pin_admits,
    chain_forwards_owner_result, chain_forwards_return_to_observed_hops,
    chain_forwards_to_observed_hops, chain_passes_effect_target_to_observed_hops,
    field_projection_receipt, helper_only_reach, hop_reach_keeps_weak_oracle_gap,
    resolve_chain_for, resolve_chain_noting_private_rule, resolve_chain_without_private_rule,
    returned_ledger, returned_ledger_caller_is_observed, selected_inherent_calls,
    single_tuple_field_type,
};
pub(in crate::analysis) use hop_polling::{PolledHops, related_through_polled_hops};
pub(in crate::analysis) use implicit_call::{
    pre_cap_syntax_only, withhold_destructor_credit, withhold_implicit_call_gap,
};
#[cfg(test)]
pub(in crate::analysis) use indirect_owner::{
    item_binding_read_count, owner_item_ask_count, owner_item_scan_count,
};
pub(in crate::analysis) use indirect_owner::{
    oracle_owner_call_is_shadowed, related_tests_reach_owner_indirectly,
    withhold_indirect_owner_gap,
};
pub(in crate::analysis) use infection::{
    OwnerFileSource, OwnerInputs, exercised_bool_chain_return_sink, infection_evidence_for_owner,
    is_operator_edit_agreeing_at_equality,
};
pub(in crate::analysis) use inserted_guard_return::inserted_guard_return_probe;
pub(in crate::analysis) use literal_condition::{LiteralConditionChange, literal_condition_change};
pub(in crate::analysis) use literal_length_boundary::refine_literal_length_boundary;
pub(in crate::analysis) use mask_pin::unexercised_mask_bits;
pub(in crate::analysis) use operand_pin::{
    operand_only_pin, outer_imported_names, reversed_integer_guard,
};
pub(in crate::analysis) use out_parameter::{
    assertion_out_parameter, expression_writes_parameter, file_shadows_buffer_types,
};
pub(in crate::analysis) use owner_baseline::{
    OwnerBaseline, agreeing_inputs_infection, sole_line_owner_baseline,
};
pub(in crate::analysis) use owner_pin::OldOwner;
#[cfg(test)]
pub(in crate::analysis) use owner_pin::SCAN_LOG;
pub(in crate::analysis) use owner_pin::constant_body::{
    changes_whole_boolean_body, returned_call_became_a_constant,
};
pub(in crate::analysis) use owner_pin::float_tail::{ArmFloatChange, attributes_inert};
pub(in crate::analysis) use owner_pin::float_tail::{
    FloatWidth, float_literal_value as float_literal,
};
pub(in crate::analysis) use owner_pin::nested_parallelism_allowed;
#[cfg(test)]
pub(in crate::analysis) use owner_pin::owner_macro_binding_sites_built;
pub(in crate::analysis) use owner_pin::prime_owner_macro_binding_sites;
pub(in crate::analysis) use owner_pin::written_imports_reach_owner;
pub(in crate::analysis) use owner_pin::{
    AssertionRefusal, EditedFiles, OwnerPinSyntax, OwnerReturnPin, WithheldMacroBindings,
    claims_payload_eq_candidates, direct_call_name, early_err_may_share_its_value,
    equality_condition_operands, expected_operand_value, function_declaration_is_async,
    helper_pins_owner_call, literal_matches_assertion_operands, matches_owner_ok,
    offset_core_is_primitive_integer, owner_builds_declared_error_variant,
    owner_file_keeps_integer_names, owner_uses_rebound_integer_name, pin_scope_needs,
    returned_closure_pin_required, targeted_free_call_reaches_owner, targeted_name_is_alias,
    targeted_type_name_is_unresolved, trait_impl_self_type_names, whole_word_offsets,
};
pub(in crate::analysis) use owner_pin::{
    FallibleCheckReceipt, derived_fields_compare_by_value, fallible_check_receipt,
};
pub(in crate::analysis) use owner_shape::is_assertion_shaped_owner;
pub(in crate::analysis) use owner_value_sink::{
    OwnerValueFlow, bool_field_assertion, helper_answer, helper_ignores_its_argument,
    helper_tuple_projection_masks_kept_component, owner_field_value_flow,
    owner_record_read_masked_anywhere, owner_tuple_component_read_masked_anywhere,
    owner_value_masked_by_wrapping_helper, same_file_super_glob, use_may_rebind_owner,
};
pub(in crate::analysis) use panic_guard::{paired_panic_guard, panic_guard_summary};
pub(in crate::analysis) use panic_text_change::{
    PANIC_TEXT_NEXT_STEP, PanicTextChange, panic_text_change,
};
pub(in crate::analysis) use pinned_shape::{
    withhold_pinned_shape_gap, withhold_result_collect_err_pin,
};
pub(in crate::analysis) use propagation_witness::owned_text_return_witness;
pub(in crate::analysis) use propagation_witness::{
    ENTERED_EXIT_LIMITATION, PathCompleteness, entered_exit_witness,
};
pub(in crate::analysis) use propagation_witness::{
    PropagationWitnessV1, VectorPushComparison, assertion_compares_hand_built_field,
    assertion_observes_collection_argument, assertion_observes_direct_collection_for_probe,
    assertion_pins_pushed_collection_count, assigned_field_path, concat_literal_tail,
    concat_tail_witness, current_path_witness_with_operators, direct_collection_call_reaches_read,
    direct_collection_mutation_receiver, field_assignment_target, owner_may_exit_before_line,
    pushed_payload_agrees_at_every_call, pushed_payload_lacks_separating_input,
    retain_returned_ledger, returned_ledger_witness, sole_pushed_buffer_at,
    test_count_pins_pushed_collection, test_counts_pushed_collection_argument,
};
pub(in crate::analysis) use propagation_witness::{
    changes_constant_owner_tail, changes_sibling_direct_return_tail_probe,
    constant_tail_change_witness, constant_tail_witness, early_return_literal_witness,
    fallible_literal_witness, field_read_tail_witness, format_tail_witness, names_function_twice,
    result_map_witness,
};
pub(in crate::analysis) use reach::file_is_a_program_entry;
#[cfg(test)]
pub(in crate::analysis) use reach::take_external_docs_parse_count;
pub(in crate::analysis) use reach::unchained_language_dispatch_caller;
pub(in crate::analysis) use reach::{
    ProximityMacros, UnseenReachNames, chain_language_dispatch_caller, includes_external_docs_with,
    invokes_opaque_macro, is_proximity_only, is_trait_impl_method,
    names_identifier_outside_fn_definition, out_of_root_member_identity,
    owner_may_be_reached_unseen, owner_runs_through_language_dispatch,
    owner_tested_through_production_caller, owner_unreferenced_in_workspace,
    reach_evidence_reading_macros, relation_establishes_reach, skipped_source_names_any,
};
pub(in crate::analysis) use receiver_state::withhold_receiver_state_gap;
pub(in crate::analysis) use receiver_unestablished::{
    mark_receiver_unestablished, withhold_receiver_unestablished_gap,
};
pub(in crate::analysis) use refusal_miss::{
    RefusalMemo, assertion_refusal_counts_as_analyzer_limit, name_forwarded_callback_limits,
    split_assertion_not_credited_misses,
};
pub(in crate::analysis) use related_tests::DependentPackageAdmission;
pub(in crate::analysis) use related_tests::enters_chain_by_name_alone;
pub(in crate::analysis) use related_tests::{
    DependencyEdgeContext, RelatedTestCandidateIndex,
    assertion_calls_only_a_free_function_namesake, assertion_pins_display_string,
    body_contains_owner_call, call_text_may_call_free_function, changes_only_string_literals,
    companion_scope_admits, find_related_tests_with_candidate_index, free_helper_call_resolves,
    impl_self_type_name, inherent_owner_call_resolves, is_display_fmt_owner, is_drop_destructor,
    is_free_function_call_at, is_partial_eq_method, manifests_with_unindexed_files,
    method_call_resolves_to_impl, module_stem, own_crate_qualified_owner_path,
    owner_call_is_direct, owner_call_selects_generic_sibling, owner_call_text,
    owner_dispatch_trait, owner_impl_identity_shadowed, owner_trait_name, package_prefix,
    requires_inherent_receiver_identity, resolves_method_in_prefix, test_calls_free_function,
};
pub(in crate::analysis) use removed_owner_lines::{
    one_line_tail_change, whole_body_tail_lost_its_old_return,
};
pub(crate) use reveal::HELPER_VALUE_REACH_ONLY;
pub(in crate::analysis) use reveal::HELPER_VALUE_REACH_ONLY_NEXT_STEP;
#[cfg(feature = "lang-rust")]
pub(in crate::analysis) use reveal::RELATED_TESTS_RENDER_CAP;
pub(in crate::analysis) use reveal::assertion_comparison_operands;
pub(in crate::analysis) use uncalled_chain::UncalledChain;
pub(in crate::analysis) use wrapped_tail::one_line_tail;
// #13037: the row-miss wording reads the same self-comparison rule that caps
// the strength, so the two cannot disagree.
pub(in crate::analysis) use macro_item_names::macro_may_define_item_named;
pub(in crate::analysis) use old_value_returned::OldValueReturned;
pub(crate) use reveal::compares_value_with_its_own_copy;
pub(in crate::analysis) use reveal::is_inline_expect_snapshot;
use reveal::shows_a_filled_result;
pub(in crate::analysis) use reveal::unconditional_owner_insert_field;
pub(in crate::analysis) use reveal::wrapper_error_seam_expression;
pub(in crate::analysis) use reveal::{
    ASSERTION_CONTEXT_UNESTABLISHED, ASSERTION_CONTEXT_UNESTABLISHED_DISCRIMINATE_SUMMARY,
    ASSERTIONS_NOT_OBSERVING_DISCRIMINATE_SUMMARY, FileUseStatements,
    NO_ASSERTION_DISCRIMINATE_SUMMARY, NO_OBSERVING_ASSERTION_SUMMARY, oracle_crediting_relations,
};
pub(in crate::analysis) use reveal::{LineReach, PLAIN_MACROS, callee_for_function, line_reach};
pub(in crate::analysis) use reveal::{
    MovedExpectations, OwnerGuardChange, RecordFieldLine, ReturnOracleAdmission,
    contains_as_whole_word, owner_returns_record, predicate_initialized_field,
};
pub(in crate::analysis) use reveal::{
    NO_REACHABLE_TEST_DISCRIMINATE_SUMMARY, NO_REACHABLE_TEST_OBSERVE_SUMMARY,
};
pub(in crate::analysis) use reveal::{
    assertion_shares_only_constant_names, file_imports_foreign_callee_name_in_test_file,
    file_use_statements, only_proximity_oracles, reveal_outcome, use_statement_binds_name,
};
pub(in crate::analysis) use slice_boundary::refine_slice_boundary;
pub(in crate::analysis) use slice_counter_boundary::refine_slice_counter_boundary;
pub(in crate::analysis) use text_boundary::refine_text_boundary;
pub(in crate::analysis) use unary_tail::{UnaryOperator, UnaryTailChange, unary_tail_change};
pub(in crate::analysis) use unpolled_future::withhold_unpolled_future_gap;
pub(in crate::analysis) use written_field_read::{WrittenField, assertion_misses_written_field};
// RIPR-SPEC-0106: re-export the variant parsers so test_grip_evidence.rs can
// apply variant-binding without reaching into the private `text` submodule.
pub(in crate::analysis) use text::{
    changed_error_variant, enclosing_err_construction, enum_variant_values,
    error_constructor_call_paths, error_constructor_payloads, error_result_payload_literal_sets,
    error_result_payload_numeric_literals, exact_error_variant, is_wildcard_discard_binding,
    numeric_err_literal_parseable, numeric_err_literals_differ, numeric_err_literals_equal,
    one_line_call_text, rust_string_literals,
};
// RIPR-SPEC-0114: bounded transitive-reach walk for Rust no_static_path findings.
// RIPR-SPEC-0115: the walk now returns a witness so the limitation can name the
// witnessing test (file:line) and the entry public-API symbol.
pub(in crate::analysis) use transitive_reach::{
    InheritedGraphCounter, MAX_TRANSITIVE_DEPTH, MacroReachWitness, RUST_MACRO_REACH_MESSAGE,
    RUST_TRAIT_DISPATCH_AMBIGUITY_MESSAGE, RUST_TRANSITIVE_REACH_MESSAGE, TraitDispatchAmbiguity,
    TransitiveReachIndex, TransitiveWitness, calls_after_definition, macro_reach_limit_kind,
    macro_reach_limitation_detail_lines, macro_reach_witness_pointer,
    trait_dispatch_ambiguity_detail_lines, trait_dispatch_ambiguity_pointer,
    transitive_reach_limit_kind, transitive_reach_limitation_detail_lines,
    transitive_reach_witness_pointer,
};

pub(in crate::analysis) use arm_selection::test_shadows_owner;
pub(in crate::analysis) use helper_transfer::namesake_delegation_chain;
pub(in crate::analysis) use helper_transfer::owner_is_unique_beside_tests;

pub(in crate::analysis) use targeted_calls::{TargetedCallShape, TargetedCallSyntax};

pub(in crate::analysis) use related_tests::assertion_misses_parse_result;

pub(in crate::analysis) use call_identity::{
    call_sits_in_an_unsettled_macro, cfg_predicate, test_calls_the_owner_in_its_dependency,
};
pub(in crate::analysis) use related_tests::call_text_only_calls_free_function;
pub(in crate::analysis) use related_tests::call_text_spells_bare_free_call;
pub(in crate::analysis) use related_tests::free_function_call_text;
