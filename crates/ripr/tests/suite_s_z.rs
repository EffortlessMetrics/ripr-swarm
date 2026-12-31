//! One test program for many integration test files (#12914): other files whose names start with `s`, `t`, `u`, `v`, `w`, `x`, `y`, `z`.
//!
//! Each file below is a module here and is not built as its own program,
//! because `crates/ripr/Cargo.toml` lists it with `test = false`. Run one
//! file's tests with `cargo test -p ripr --test suite_s_z <file>::`.
//! `docs/TESTING.md` ("Integration test suites") says how to add a file
//! and which files stay their own program.

#![allow(clippy::duplicate_mod, reason = "each member mounts shared helpers")]

#[path = "same_line_call_inputs.rs"]
mod same_line_call_inputs;
#[path = "same_name_in_two_packages.rs"]
mod same_name_in_two_packages;
#[path = "same_type_name_in_two_files.rs"]
mod same_type_name_in_two_files;
#[path = "sarif_uri_identity.rs"]
mod sarif_uri_identity;
#[path = "scanner_path_states.rs"]
mod scanner_path_states;
#[path = "scoped_drill_in.rs"]
mod scoped_drill_in;
#[path = "sealed_assertion_21140.rs"]
mod sealed_assertion_21140;
#[path = "selector_miss_editor_fixture.rs"]
mod selector_miss_editor_fixture;
#[path = "self_type_respelling.rs"]
mod self_type_respelling;
#[path = "setter_field_read_21911.rs"]
mod setter_field_read_21911;
#[path = "settled_test_crates.rs"]
mod settled_test_crates;
#[path = "shared_cfg_gate_owner_pin.rs"]
mod shared_cfg_gate_owner_pin;
#[path = "short_circuit_operand.rs"]
mod short_circuit_operand;
#[path = "short_circuit_or_tail.rs"]
mod short_circuit_or_tail;
#[path = "should_panic_limit.rs"]
mod should_panic_limit;
#[path = "sibling_effect_oracle.rs"]
mod sibling_effect_oracle;
#[path = "sibling_module_forward_credit.rs"]
mod sibling_module_forward_credit;
#[path = "sibling_module_import.rs"]
mod sibling_module_import;
#[path = "single_exit_unwrap_pin.rs"]
mod single_exit_unwrap_pin;
#[path = "slice_boundary.rs"]
mod slice_boundary;
#[path = "slice_counter_oracle_independence.rs"]
mod slice_counter_oracle_independence;
#[path = "slice_direct_calls.rs"]
mod slice_direct_calls;
#[path = "smoke_only_repair_start_17378.rs"]
mod smoke_only_repair_start_17378;
#[path = "snapshot_field_admission.rs"]
mod snapshot_field_admission;
#[path = "snapshot_return_admission.rs"]
mod snapshot_return_admission;
#[path = "spec0236_7958.rs"]
mod spec0236_7958;
#[path = "spec_b_binding_contracts.rs"]
mod spec_b_binding_contracts;
#[path = "spelled_inherent_owner_path.rs"]
mod spelled_inherent_owner_path;
#[path = "stage_metamorphic.rs"]
mod stage_metamorphic;
#[path = "stage_test_attribution_13453.rs"]
mod stage_test_attribution_13453;
#[path = "stale_temp_sweep.rs"]
mod stale_temp_sweep;
#[path = "standard_wrapper_disclosure.rs"]
mod standard_wrapper_disclosure;
#[path = "starter_examples.rs"]
mod starter_examples;
#[path = "std_call_change_20337.rs"]
mod std_call_change_20337;
#[path = "string_continuation_text_probe_family.rs"]
mod string_continuation_text_probe_family;
#[path = "string_exit_other_input_20831.rs"]
mod string_exit_other_input_20831;
#[path = "subdirectory_root_repair_route.rs"]
mod subdirectory_root_repair_route;
#[path = "summary_comment_ledger_row.rs"]
mod summary_comment_ledger_row;
#[path = "suppression_warning_pointer.rs"]
mod suppression_warning_pointer;
#[path = "tail_witness_cfg_twin.rs"]
mod tail_witness_cfg_twin;
#[path = "task_first_facade.rs"]
mod task_first_facade;
#[path = "template_saved_as_rust.rs"]
mod template_saved_as_rust;
#[path = "terminal_guard_unfilled_expected.rs"]
mod terminal_guard_unfilled_expected;
#[path = "terminal_styling_inert.rs"]
mod terminal_styling_inert;
#[path = "test_file_macro_crate_path.rs"]
mod test_file_macro_crate_path;
#[path = "test_file_type_call_identity.rs"]
mod test_file_type_call_identity;
#[path = "tested_private_helper_reach_21668.rs"]
mod tested_private_helper_reach_21668;
#[path = "through_second_crate.rs"]
mod through_second_crate;
#[path = "tier_value_flow_13037.rs"]
mod tier_value_flow_13037;
#[path = "tokio_select_versions_20595.rs"]
mod tokio_select_versions_20595;
#[path = "trait_owner_rival_receiver.rs"]
mod trait_owner_rival_receiver;
#[path = "trait_value_held_by_tests.rs"]
mod trait_value_held_by_tests;
#[path = "troubleshooting_guide.rs"]
mod troubleshooting_guide;
#[path = "try_operand_in_test_assertion.rs"]
mod try_operand_in_test_assertion;
#[path = "trybuild_fixture_disclosure.rs"]
mod trybuild_fixture_disclosure;
#[path = "trybuild_pass_credit.rs"]
mod trybuild_pass_credit;
#[path = "tuple_agreeing_operand_19602.rs"]
mod tuple_agreeing_operand_19602;
#[path = "tuple_destructured_receiver.rs"]
mod tuple_destructured_receiver;
#[path = "tuple_element_binding_return.rs"]
mod tuple_element_binding_return;
#[path = "two_changed_bindings_one_predicate.rs"]
mod two_changed_bindings_one_predicate;
#[path = "typed_public_error_check_vertical.rs"]
mod typed_public_error_check_vertical;
#[path = "unary_tail_return_pin.rs"]
mod unary_tail_return_pin;
#[path = "uncalled_function_repair_start.rs"]
mod uncalled_function_repair_start;
#[path = "uncertain_delivery_helper.rs"]
mod uncertain_delivery_helper;
#[path = "unchanged_closure_tail.rs"]
mod unchanged_closure_tail;
#[path = "unindexed_guidance.rs"]
mod unindexed_guidance;
#[path = "unindexed_member_own_path.rs"]
mod unindexed_member_own_path;
#[path = "unit_error_variant_other_exit.rs"]
mod unit_error_variant_other_exit;
#[path = "unit_struct_super_import.rs"]
mod unit_struct_super_import;
#[path = "unit_success_check.rs"]
mod unit_success_check;
#[path = "unmoved_argument_20444.rs"]
mod unmoved_argument_20444;
#[path = "unobserved_change.rs"]
mod unobserved_change;
#[path = "unowned_literal_edit.rs"]
mod unowned_literal_edit;
#[path = "unparsed_file_own_crate.rs"]
mod unparsed_file_own_crate;
#[path = "unpolled_future_limit.rs"]
mod unpolled_future_limit;
#[path = "unread_assertion_macro_row.rs"]
mod unread_assertion_macro_row;
#[path = "unread_boundary_argument.rs"]
mod unread_boundary_argument;
#[path = "unread_boundary_input.rs"]
mod unread_boundary_input;
#[path = "unread_include_beside_macro.rs"]
mod unread_include_beside_macro;
#[path = "unread_owner_result_field_repair_start.rs"]
mod unread_owner_result_field_repair_start;
#[path = "unrun_assertion_receipt.rs"]
mod unrun_assertion_receipt;
#[path = "unsafe_context.rs"]
mod unsafe_context;
#[path = "untaken_field_default.rs"]
mod untaken_field_default;
#[path = "untouched_part_read_22068.rs"]
mod untouched_part_read_22068;
#[path = "untracked_module_closing_line.rs"]
mod untracked_module_closing_line;
#[path = "unwritten_array_element.rs"]
mod unwritten_array_element;
#[path = "user_journeys.rs"]
mod user_journeys;
#[path = "utoipa_route_path_argument.rs"]
mod utoipa_route_path_argument;
#[path = "value_fact_literal_compat.rs"]
mod value_fact_literal_compat;
#[path = "value_fact_witness_file.rs"]
mod value_fact_witness_file;
#[path = "value_guard_limit.rs"]
mod value_guard_limit;
#[path = "variant_field_pattern.rs"]
mod variant_field_pattern;
#[path = "vec_index_projection_input_separation.rs"]
mod vec_index_projection_input_separation;
#[path = "verdict_binding_controls.rs"]
mod verdict_binding_controls;
#[path = "verdict_invariants.rs"]
mod verdict_invariants;
#[path = "verification_erased_edits.rs"]
mod verification_erased_edits;
#[path = "verification_result.rs"]
mod verification_result;
#[path = "weak_reach_hint.rs"]
mod weak_reach_hint;
#[path = "whole_tree_constant_boundary.rs"]
mod whole_tree_constant_boundary;
#[path = "whole_value_expected_binding.rs"]
mod whole_value_expected_binding;
#[path = "workflow_command_lines_17467.rs"]
mod workflow_command_lines_17467;
#[path = "workflow_publish_interruption.rs"]
mod workflow_publish_interruption;
#[path = "workspace_feature_unification.rs"]
mod workspace_feature_unification;
#[path = "worktree_limitation_readers.rs"]
mod worktree_limitation_readers;
#[path = "wrapped_call_arguments_helper_chain.rs"]
mod wrapped_call_arguments_helper_chain;
#[path = "wrapper_fixed_argument.rs"]
mod wrapper_fixed_argument;
#[path = "wrapping_helper_20329.rs"]
mod wrapping_helper_20329;
#[path = "zero_factor_product_19699.rs"]
mod zero_factor_product_19699;
