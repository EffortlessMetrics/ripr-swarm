//! One test program for many integration test files (#12914): files named `typescript_*` and `javascript_*`.
//!
//! Each file below is a module here and is not built as its own program,
//! because `crates/ripr/Cargo.toml` lists it with `test = false`. Run one
//! file's tests with `cargo test -p ripr --test suite_typescript <file>::`.
//! `docs/TESTING.md` ("Integration test suites") says how to add a file
//! and which files stay their own program.

#![allow(clippy::duplicate_mod, reason = "each member mounts shared helpers")]

#[path = "javascript_commonjs_untaken_branch.rs"]
mod javascript_commonjs_untaken_branch;
#[path = "javascript_loose_literal_type_change.rs"]
mod javascript_loose_literal_type_change;
#[path = "javascript_node_test_selection.rs"]
mod javascript_node_test_selection;
#[path = "javascript_owner_double_object_assign.rs"]
mod javascript_owner_double_object_assign;
#[path = "javascript_require_other_file.rs"]
mod javascript_require_other_file;
#[path = "javascript_shared_keyword_token.rs"]
mod javascript_shared_keyword_token;
#[path = "javascript_strict_value_witnesses.rs"]
mod javascript_strict_value_witnesses;
#[path = "typescript_added_alternative.rs"]
mod typescript_added_alternative;
#[path = "typescript_added_fallback.rs"]
mod typescript_added_fallback;
#[path = "typescript_added_guard.rs"]
mod typescript_added_guard;
#[path = "typescript_added_operand.rs"]
mod typescript_added_operand;
#[path = "typescript_added_term_early_exit.rs"]
mod typescript_added_term_early_exit;
#[path = "typescript_alias_scan_nesting_budget.rs"]
mod typescript_alias_scan_nesting_budget;
#[path = "typescript_argument_boundary.rs"]
mod typescript_argument_boundary;
#[path = "typescript_argument_field.rs"]
mod typescript_argument_field;
#[path = "typescript_argument_shape_guard.rs"]
mod typescript_argument_shape_guard;
#[path = "typescript_asserted_binding.rs"]
mod typescript_asserted_binding;
#[path = "typescript_ava_serial_registration.rs"]
mod typescript_ava_serial_registration;
#[path = "typescript_ava_snapshot.rs"]
mod typescript_ava_snapshot;
#[path = "typescript_block_comment_line_structure.rs"]
mod typescript_block_comment_line_structure;
#[path = "typescript_bom_source.rs"]
mod typescript_bom_source;
#[path = "typescript_boolean_projection.rs"]
mod typescript_boolean_projection;
#[path = "typescript_boundary_throw_repair.rs"]
mod typescript_boundary_throw_repair;
#[path = "typescript_callback_argument.rs"]
mod typescript_callback_argument;
#[path = "typescript_callers_with_tests.rs"]
mod typescript_callers_with_tests;
#[path = "typescript_class_field_initializer.rs"]
mod typescript_class_field_initializer;
#[path = "typescript_class_source_prototype_writes.rs"]
mod typescript_class_source_prototype_writes;
#[path = "typescript_clause_boundary_witness.rs"]
mod typescript_clause_boundary_witness;
#[path = "typescript_collapsed_condition.rs"]
mod typescript_collapsed_condition;
#[path = "typescript_collapsed_observation.rs"]
mod typescript_collapsed_observation;
#[path = "typescript_collapsed_ternary.rs"]
mod typescript_collapsed_ternary;
#[path = "typescript_conditional_test_skip_21705.rs"]
mod typescript_conditional_test_skip_21705;
#[path = "typescript_default_applied.rs"]
mod typescript_default_applied;
#[path = "typescript_default_export_factory.rs"]
mod typescript_default_export_factory;
#[path = "typescript_default_export_spy.rs"]
mod typescript_default_export_spy;
#[path = "typescript_default_spy_note.rs"]
mod typescript_default_spy_note;
#[path = "typescript_default_static_method.rs"]
mod typescript_default_static_method;
#[path = "typescript_destructured_class_shadow.rs"]
mod typescript_destructured_class_shadow;
#[path = "typescript_dropped_boolean_operand.rs"]
mod typescript_dropped_boolean_operand;
#[path = "typescript_early_exit_before_change.rs"]
mod typescript_early_exit_before_change;
#[path = "typescript_effect_literal_pair.rs"]
mod typescript_effect_literal_pair;
#[path = "typescript_effect_owner_result_alias.rs"]
mod typescript_effect_owner_result_alias;
#[path = "typescript_effect_unrelated_state_assertion.rs"]
mod typescript_effect_unrelated_state_assertion;
#[path = "typescript_entry_differential.rs"]
mod typescript_entry_differential;
#[path = "typescript_environment_conditional_assertion.rs"]
mod typescript_environment_conditional_assertion;
#[path = "typescript_equal_partial_expected.rs"]
mod typescript_equal_partial_expected;
#[path = "typescript_erased_signature.rs"]
mod typescript_erased_signature;
#[path = "typescript_error_class_only_change.rs"]
mod typescript_error_class_only_change;
#[path = "typescript_exact_lossy_actual.rs"]
mod typescript_exact_lossy_actual;
#[path = "typescript_expected_value_shape_wording.rs"]
mod typescript_expected_value_shape_wording;
#[path = "typescript_extend_plugin.rs"]
mod typescript_extend_plugin;
#[path = "typescript_fact_cache_root_spelling.rs"]
mod typescript_fact_cache_root_spelling;
#[path = "typescript_focused_registration.rs"]
mod typescript_focused_registration;
#[path = "typescript_helper_construction.rs"]
mod typescript_helper_construction;
#[path = "typescript_implicit_promise_return.rs"]
mod typescript_implicit_promise_return;
#[path = "typescript_inline_array_return.rs"]
mod typescript_inline_array_return;
#[path = "typescript_inline_guard_throw.rs"]
mod typescript_inline_guard_throw;
#[path = "typescript_jest_script_config_verify.rs"]
mod typescript_jest_script_config_verify;
#[path = "typescript_jsx_owner_render.rs"]
mod typescript_jsx_owner_render;
#[path = "typescript_jsx_render_credit.rs"]
mod typescript_jsx_render_credit;
#[path = "typescript_jsx_unread_check.rs"]
mod typescript_jsx_unread_check;
#[path = "typescript_literal_inputs_agree.rs"]
mod typescript_literal_inputs_agree;
#[path = "typescript_loaded_module_prototype_write.rs"]
mod typescript_loaded_module_prototype_write;
#[path = "typescript_loaded_static_member_write.rs"]
mod typescript_loaded_static_member_write;
#[path = "typescript_many_tests_one_file.rs"]
mod typescript_many_tests_one_file;
#[path = "typescript_math_boundary_21469.rs"]
mod typescript_math_boundary_21469;
#[path = "typescript_mocha_verify_command.rs"]
mod typescript_mocha_verify_command;
#[path = "typescript_mock_beside_change.rs"]
mod typescript_mock_beside_change;
#[path = "typescript_mock_file_scope.rs"]
mod typescript_mock_file_scope;
#[path = "typescript_module_siblings_witnesses.rs"]
mod typescript_module_siblings_witnesses;
#[path = "typescript_module_string_read.rs"]
mod typescript_module_string_read;
#[path = "typescript_monorepo_package_alias.rs"]
mod typescript_monorepo_package_alias;
#[path = "typescript_multiline_object_sibling_field.rs"]
mod typescript_multiline_object_sibling_field;
#[path = "typescript_named_object_calls.rs"]
mod typescript_named_object_calls;
#[path = "typescript_namespace_member_chain.rs"]
mod typescript_namespace_member_chain;
#[path = "typescript_nested_package_verify_cwd.rs"]
mod typescript_nested_package_verify_cwd;
#[path = "typescript_new_default_mock.rs"]
mod typescript_new_default_mock;
#[path = "typescript_no_config_detection.rs"]
mod typescript_no_config_detection;
#[path = "typescript_node_test_member_registration.rs"]
mod typescript_node_test_member_registration;
#[path = "typescript_object_method_replacement.rs"]
mod typescript_object_method_replacement;
#[path = "typescript_object_methods.rs"]
mod typescript_object_methods;
#[path = "typescript_offpath_mocks.rs"]
mod typescript_offpath_mocks;
#[path = "typescript_one_line_method.rs"]
mod typescript_one_line_method;
#[path = "typescript_one_line_return.rs"]
mod typescript_one_line_return;
#[path = "typescript_operand_comparison_far_input.rs"]
mod typescript_operand_comparison_far_input;
#[path = "typescript_other_package_import.rs"]
mod typescript_other_package_import;
#[path = "typescript_owner_first_related_tests.rs"]
mod typescript_owner_first_related_tests;
#[path = "typescript_package_test_script.rs"]
mod typescript_package_test_script;
#[path = "typescript_paths_case_variant.rs"]
mod typescript_paths_case_variant;
#[path = "typescript_paths_directory_target.rs"]
mod typescript_paths_directory_target;
#[path = "typescript_preview_refusal_circle.rs"]
mod typescript_preview_refusal_circle;
#[path = "typescript_projected_read.rs"]
mod typescript_projected_read;
#[path = "typescript_prototype_replacement.rs"]
mod typescript_prototype_replacement;
#[path = "typescript_push_argument_observation.rs"]
mod typescript_push_argument_observation;
#[path = "typescript_push_onto_returned_array.rs"]
mod typescript_push_onto_returned_array;
#[path = "typescript_query_string_guard.rs"]
mod typescript_query_string_guard;
#[path = "typescript_read_budget.rs"]
mod typescript_read_budget;
#[path = "typescript_ref_write_later_read.rs"]
mod typescript_ref_write_later_read;
#[path = "typescript_reindented_lines.rs"]
mod typescript_reindented_lines;
#[path = "typescript_rejected_error_fields.rs"]
mod typescript_rejected_error_fields;
#[path = "typescript_related_test_discovery.rs"]
mod typescript_related_test_discovery;
#[path = "typescript_related_test_one_selection.rs"]
mod typescript_related_test_one_selection;
#[path = "typescript_related_test_reports.rs"]
mod typescript_related_test_reports;
#[path = "typescript_render_hook_result.rs"]
mod typescript_render_hook_result;
#[path = "typescript_replaced_methods.rs"]
mod typescript_replaced_methods;
#[path = "typescript_replaced_owner_function.rs"]
mod typescript_replaced_owner_function;
#[path = "typescript_response_body.rs"]
mod typescript_response_body;
#[path = "typescript_returned_member_effect.rs"]
mod typescript_returned_member_effect;
#[path = "typescript_rewritten_owner.rs"]
mod typescript_rewritten_owner;
#[path = "typescript_runner_alias_stubs.rs"]
mod typescript_runner_alias_stubs;
#[path = "typescript_same_module_safe_action.rs"]
mod typescript_same_module_safe_action;
#[path = "typescript_script_dispatch_verify_command.rs"]
mod typescript_script_dispatch_verify_command;
#[path = "typescript_setup_file_mocks.rs"]
mod typescript_setup_file_mocks;
#[path = "typescript_single_value_check.rs"]
mod typescript_single_value_check;
#[path = "typescript_spy_count_forms.rs"]
mod typescript_spy_count_forms;
#[path = "typescript_spy_other_method.rs"]
mod typescript_spy_other_method;
#[path = "typescript_structural_sibling_oracle.rs"]
mod typescript_structural_sibling_oracle;
#[path = "typescript_subpath_imports.rs"]
mod typescript_subpath_imports;
#[path = "typescript_suite_value.rs"]
mod typescript_suite_value;
#[path = "typescript_table_forms.rs"]
mod typescript_table_forms;
#[path = "typescript_tested_caller.rs"]
mod typescript_tested_caller;
#[path = "typescript_testing_modules.rs"]
mod typescript_testing_modules;
#[path = "typescript_throw_snapshot_boundary.rs"]
mod typescript_throw_snapshot_boundary;
#[path = "typescript_truncated_discovery.rs"]
mod typescript_truncated_discovery;
#[path = "typescript_tsc_outdir_ignored_emit.rs"]
mod typescript_tsc_outdir_ignored_emit;
#[path = "typescript_tsconfig_alias_default.rs"]
mod typescript_tsconfig_alias_default;
#[path = "typescript_type_test_stems.rs"]
mod typescript_type_test_stems;
#[path = "typescript_unawaited_async_owner.rs"]
mod typescript_unawaited_async_owner;
#[path = "typescript_uninvoked_expect.rs"]
mod typescript_uninvoked_expect;
#[path = "typescript_unread_component_route.rs"]
mod typescript_unread_component_route;
#[path = "typescript_unrecognized_runner.rs"]
mod typescript_unrecognized_runner;
#[path = "typescript_unseen_change.rs"]
mod typescript_unseen_change;
#[path = "typescript_unseen_write.rs"]
mod typescript_unseen_write;
#[path = "typescript_uvu_suites.rs"]
mod typescript_uvu_suites;
#[path = "typescript_vitest_config_selection.rs"]
mod typescript_vitest_config_selection;
#[path = "typescript_vitest_match_object.rs"]
mod typescript_vitest_match_object;
#[path = "typescript_vitest_reexport.rs"]
mod typescript_vitest_reexport;
#[path = "typescript_wait_for.rs"]
mod typescript_wait_for;
#[path = "typescript_wrapped_callee.rs"]
mod typescript_wrapped_callee;
#[path = "typescript_wrapped_constructor_receiver.rs"]
mod typescript_wrapped_constructor_receiver;
#[path = "typescript_zone_callbacks.rs"]
mod typescript_zone_callbacks;
