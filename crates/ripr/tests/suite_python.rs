//! One test program for many integration test files (#12914): files named `python_*`.
//!
//! Each file below is a module here and is not built as its own program,
//! because `crates/ripr/Cargo.toml` lists it with `test = false`. Run one
//! file's tests with `cargo test -p ripr --test suite_python <file>::`.
//! `docs/TESTING.md` ("Integration test suites") says how to add a file
//! and which files stay their own program.

#![allow(clippy::duplicate_mod, reason = "each member mounts shared helpers")]

#[path = "python_20389_python_field_default_credit.rs"]
mod python_20389_python_field_default_credit;
#[path = "python_20393_python_early_raise_call_branch.rs"]
mod python_20393_python_early_raise_call_branch;
#[path = "python_argument_raise_first.rs"]
mod python_argument_raise_first;
#[path = "python_bom_source.rs"]
mod python_bom_source;
#[path = "python_caller_reach.rs"]
mod python_caller_reach;
#[path = "python_case_variant_sibling.rs"]
mod python_case_variant_sibling;
#[path = "python_cast_only_edit.rs"]
mod python_cast_only_edit;
#[path = "python_closure_argument.rs"]
mod python_closure_argument;
#[path = "python_collection_selection.rs"]
mod python_collection_selection;
#[path = "python_compound_statement_exit.rs"]
mod python_compound_statement_exit;
#[path = "python_config_fifos.rs"]
mod python_config_fifos;
#[path = "python_conftest_guarded_collect_ignore.rs"]
mod python_conftest_guarded_collect_ignore;
#[path = "python_constructor_raise_runs_first_card.rs"]
mod python_constructor_raise_runs_first_card;
#[path = "python_decorator_families.rs"]
mod python_decorator_families;
#[path = "python_deleted_decorator.rs"]
mod python_deleted_decorator;
#[path = "python_derived_numeric_local_boundary.rs"]
mod python_derived_numeric_local_boundary;
#[path = "python_diff_parse_failure.rs"]
mod python_diff_parse_failure;
#[path = "python_django_manage_test_route.rs"]
mod python_django_manage_test_route;
#[path = "python_django_unittest.rs"]
mod python_django_unittest;
#[path = "python_docstring_over_code.rs"]
mod python_docstring_over_code;
#[path = "python_effect_only_edit_result_credit.rs"]
mod python_effect_only_edit_result_credit;
#[path = "python_environment_default_cli.rs"]
mod python_environment_default_cli;
#[path = "python_every_dunder_names_class.rs"]
mod python_every_dunder_names_class;
#[path = "python_example_files.rs"]
mod python_example_files;
#[path = "python_export_list.rs"]
mod python_export_list;
#[path = "python_guarded_arm_caller_rows.rs"]
mod python_guarded_arm_caller_rows;
#[path = "python_guarded_rebinding_boundary.rs"]
mod python_guarded_rebinding_boundary;
#[path = "python_guarded_test_imports.rs"]
mod python_guarded_test_imports;
#[path = "python_helper_chain_reach_limit.rs"]
mod python_helper_chain_reach_limit;
#[path = "python_hypothesis_state_machine_registration.rs"]
mod python_hypothesis_state_machine_registration;
#[path = "python_if_condition_added.rs"]
mod python_if_condition_added;
#[path = "python_imported_raise_class_sole_site.rs"]
mod python_imported_raise_class_sole_site;
#[path = "python_inserted_guard.rs"]
mod python_inserted_guard;
#[path = "python_installed_package_cross_project.rs"]
mod python_installed_package_cross_project;
#[path = "python_installed_package_path_rival.rs"]
mod python_installed_package_path_rival;
#[path = "python_length_repair_loop.rs"]
mod python_length_repair_loop;
#[path = "python_method_entries.rs"]
mod python_method_entries;
#[path = "python_missing_branch_input.rs"]
mod python_missing_branch_input;
#[path = "python_module_stand_in.rs"]
mod python_module_stand_in;
#[path = "python_moved_bound.rs"]
mod python_moved_bound;
#[path = "python_multiline_def_boundary.rs"]
mod python_multiline_def_boundary;
#[path = "python_multiline_separator.rs"]
mod python_multiline_separator;
#[path = "python_nested_packages_default_on.rs"]
mod python_nested_packages_default_on;
#[path = "python_nested_packages_root_hint.rs"]
mod python_nested_packages_root_hint;
#[path = "python_nested_project_verify_cwd.rs"]
mod python_nested_project_verify_cwd;
#[path = "python_new_function_test_repair.rs"]
mod python_new_function_test_repair;
#[path = "python_none_identity_skip_raise.rs"]
mod python_none_identity_skip_raise;
#[path = "python_object_under_module_name.rs"]
mod python_object_under_module_name;
#[path = "python_operand_activation.rs"]
mod python_operand_activation;
#[path = "python_other_behavior_assertion.rs"]
mod python_other_behavior_assertion;
#[path = "python_owner_substituted.rs"]
mod python_owner_substituted;
#[path = "python_parse_nesting.rs"]
mod python_parse_nesting;
#[path = "python_patch_of_another_function.rs"]
mod python_patch_of_another_function;
#[path = "python_patched_class_receivers.rs"]
mod python_patched_class_receivers;
#[path = "python_patched_mock_calls.rs"]
mod python_patched_mock_calls;
#[path = "python_plain_case_base.rs"]
mod python_plain_case_base;
#[path = "python_preview_refusal_circle.rs"]
mod python_preview_refusal_circle;
#[path = "python_project_of_named_test.rs"]
mod python_project_of_named_test;
#[path = "python_raising_call_api.rs"]
mod python_raising_call_api;
#[path = "python_rebound_operand_20310.rs"]
mod python_rebound_operand_20310;
#[path = "python_receiver_rebound_targets.rs"]
mod python_receiver_rebound_targets;
#[path = "python_reindented_lines.rs"]
mod python_reindented_lines;
#[path = "python_repair_attempt.rs"]
mod python_repair_attempt;
#[path = "python_repair_route_format_parity.rs"]
mod python_repair_route_format_parity;
#[path = "python_result_other_member_credit.rs"]
mod python_result_other_member_credit;
#[path = "python_runpy_module_entry.rs"]
mod python_runpy_module_entry;
#[path = "python_saved_expected.rs"]
mod python_saved_expected;
#[path = "python_src_layout_verify_confidence.rs"]
mod python_src_layout_verify_confidence;
#[path = "python_stale_raised_type_closure.rs"]
mod python_stale_raised_type_closure;
#[path = "python_unevaluated_expression.rs"]
mod python_unevaluated_expression;
#[path = "python_unread_boundary_input.rs"]
mod python_unread_boundary_input;
#[path = "python_unread_owner_result_field_repair_start.rs"]
mod python_unread_owner_result_field_repair_start;
#[path = "python_wrapped_guard.rs"]
mod python_wrapped_guard;
#[path = "python_wrapped_statement.rs"]
mod python_wrapped_statement;
