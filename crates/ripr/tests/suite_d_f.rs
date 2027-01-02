//! One test program for many integration test files (#12914): other files whose names start with `d`, `e`, `f`.
//!
//! Each file below is a module here and is not built as its own program,
//! because `crates/ripr/Cargo.toml` lists it with `test = false`. Run one
//! file's tests with `cargo test -p ripr --test suite_d_f <file>::`.
//! `docs/TESTING.md` ("Integration test suites") says how to add a file
//! and which files stay their own program.

#![allow(clippy::duplicate_mod, reason = "each member mounts shared helpers")]

#[path = "damaged_git_head_22108.rs"]
mod damaged_git_head_22108;
#[path = "dead_context_assertion_admission.rs"]
mod dead_context_assertion_admission;
#[path = "debug_assertion_limit.rs"]
mod debug_assertion_limit;
#[path = "declaration_only_lines.rs"]
mod declaration_only_lines;
#[path = "declared_target_owner_pin.rs"]
mod declared_target_owner_pin;
#[path = "declared_test_dependency_same_name.rs"]
mod declared_test_dependency_same_name;
#[path = "declared_test_target_crate_name.rs"]
mod declared_test_target_crate_name;
#[path = "declared_test_target_repair_start.rs"]
mod declared_test_target_repair_start;
#[path = "deep_use_tree_test_file.rs"]
mod deep_use_tree_test_file;
#[path = "default_base_advice.rs"]
mod default_base_advice;
#[path = "default_feature_owner_gate.rs"]
mod default_feature_owner_gate;
#[path = "default_feature_test_gate.rs"]
mod default_feature_test_gate;
#[path = "default_output_link_containment.rs"]
mod default_output_link_containment;
#[path = "default_suppression_disclosure.rs"]
mod default_suppression_disclosure;
#[path = "deleted_arm_shared_variant.rs"]
mod deleted_arm_shared_variant;
#[path = "diagnostic_witness_envelope.rs"]
mod diagnostic_witness_envelope;
#[path = "diff_json_schema.rs"]
mod diff_json_schema;
#[path = "diff_scope_properties.rs"]
mod diff_scope_properties;
#[path = "direct_collection_binding.rs"]
mod direct_collection_binding;
#[path = "direct_collection_discarded_receiver_18524.rs"]
mod direct_collection_discarded_receiver_18524;
#[path = "disabled_target_discovery.rs"]
mod disabled_target_discovery;
#[path = "display_built_text.rs"]
mod display_built_text;
#[path = "display_error_text.rs"]
mod display_error_text;
#[path = "display_error_text_producers.rs"]
mod display_error_text_producers;
#[path = "display_placeholder_edit.rs"]
mod display_placeholder_edit;
#[path = "diverging_call_error_side.rs"]
mod diverging_call_error_side;
#[path = "doc_mention_reach.rs"]
mod doc_mention_reach;
#[path = "doctest_owner_pins.rs"]
mod doctest_owner_pins;
#[path = "doctest_owner_rows.rs"]
mod doctest_owner_rows;
#[path = "doctor_cargo_toml_parse.rs"]
mod doctor_cargo_toml_parse;
#[path = "doctor_first_run_screen.rs"]
mod doctor_first_run_screen;
#[path = "doctor_git_timeout_probe.rs"]
mod doctor_git_timeout_probe;
#[path = "doctor_ignored_config_hint.rs"]
mod doctor_ignored_config_hint;
#[path = "doctor_json_schema.rs"]
mod doctor_json_schema;
#[path = "doctor_mcp_config_fifos.rs"]
mod doctor_mcp_config_fifos;
#[path = "doctor_operation_in_progress.rs"]
mod doctor_operation_in_progress;
#[path = "doctor_single_branch_base.rs"]
mod doctor_single_branch_base;
#[path = "doctor_unanalyzed_only_root.rs"]
mod doctor_unanalyzed_only_root;
#[path = "doctor_venv_census.rs"]
mod doctor_venv_census;
#[path = "documented_commands.rs"]
mod documented_commands;
#[path = "drop_call_credit.rs"]
mod drop_call_credit;
#[path = "drop_in_always_failing.rs"]
mod drop_in_always_failing;
#[path = "early_return_int_guard.rs"]
mod early_return_int_guard;
#[path = "early_return_len_guard.rs"]
mod early_return_len_guard;
#[path = "early_return_literal_guard.rs"]
mod early_return_literal_guard;
#[path = "early_return_outer_block_22696.rs"]
mod early_return_outer_block_22696;
#[path = "early_return_param_eq_guard.rs"]
mod early_return_param_eq_guard;
#[path = "early_return_scalar_literal_credit.rs"]
mod early_return_scalar_literal_credit;
#[path = "early_return_tail_crate_qualified_22622.rs"]
mod early_return_tail_crate_qualified_22622;
#[path = "early_return_tolerance_macro.rs"]
mod early_return_tolerance_macro;
#[path = "effect_carrier_std_name_shadowing.rs"]
mod effect_carrier_std_name_shadowing;
#[path = "empty_enabled_languages_advisory.rs"]
mod empty_enabled_languages_advisory;
#[path = "empty_fn_body_field_probe.rs"]
mod empty_fn_body_field_probe;
#[path = "empty_guard_table_infection.rs"]
mod empty_guard_table_infection;
#[path = "empty_macro_boundary_input.rs"]
mod empty_macro_boundary_input;
#[path = "entered_exit_credit.rs"]
mod entered_exit_credit;
#[path = "equal_branch_projection_20307.rs"]
mod equal_branch_projection_20307;
#[path = "equal_constant_respelling.rs"]
mod equal_constant_respelling;
#[path = "error_path_match_arm_alternative.rs"]
mod error_path_match_arm_alternative;
#[path = "error_path_sibling_variant.rs"]
mod error_path_sibling_variant;
#[path = "error_payload_type_name_18664.rs"]
mod error_payload_type_name_18664;
#[path = "error_sibling_pin_type_name_18691.rs"]
mod error_sibling_pin_type_name_18691;
#[path = "error_type_argument_not_a_variant_21698.rs"]
mod error_type_argument_not_a_variant_21698;
#[path = "everyday_shape_credit.rs"]
mod everyday_shape_credit;
#[path = "evidence_only_change.rs"]
mod evidence_only_change;
#[path = "evidence_refusal_next_step.rs"]
mod evidence_refusal_next_step;
#[path = "expect_test_owner_pins.rs"]
mod expect_test_owner_pins;
#[path = "explain_assertions_not_observing.rs"]
mod explain_assertions_not_observing;
#[path = "explain_location_miss_cause.rs"]
mod explain_location_miss_cause;
#[path = "extern_crate_own_library.rs"]
mod extern_crate_own_library;
#[path = "extracted_helper_header_17366.rs"]
mod extracted_helper_header_17366;
#[path = "factory_receiver_method_pin.rs"]
mod factory_receiver_method_pin;
#[path = "fallible_owner_return.rs"]
mod fallible_owner_return;
#[path = "ffi_attribute_literals.rs"]
mod ffi_attribute_literals;
#[path = "field_match_selector.rs"]
mod field_match_selector;
#[path = "field_name_for_another_reason.rs"]
mod field_name_for_another_reason;
#[path = "field_write_loop_and_unread.rs"]
mod field_write_loop_and_unread;
#[path = "field_write_seam.rs"]
mod field_write_seam;
#[path = "filter_and_map_by_name.rs"]
mod filter_and_map_by_name;
#[path = "finding_identity_contract.rs"]
mod finding_identity_contract;
#[path = "first_pr_nested_preview_project.rs"]
mod first_pr_nested_preview_project;
#[path = "first_pr_other_language_files.rs"]
mod first_pr_other_language_files;
#[path = "first_pr_run_chain.rs"]
mod first_pr_run_chain;
#[path = "first_test_preview_languages.rs"]
mod first_test_preview_languages;
#[path = "fixture_git_helper.rs"]
mod fixture_git_helper;
#[path = "fixture_pack_go.rs"]
mod fixture_pack_go;
#[path = "flat_bin_module_identity.rs"]
mod flat_bin_module_identity;
#[path = "float_literal_token_fragments.rs"]
mod float_literal_token_fragments;
#[path = "float_neither_version_pin.rs"]
mod float_neither_version_pin;
#[path = "fmt_body_dead_flow.rs"]
mod fmt_body_dead_flow;
#[path = "fmt_dispatch_live_reach.rs"]
mod fmt_dispatch_live_reach;
#[path = "fmt_helper_entry_dispatch.rs"]
mod fmt_helper_entry_dispatch;
#[path = "fmt_helper_entry_package_scope.rs"]
mod fmt_helper_entry_package_scope;
#[path = "fmt_implicit_dispatch_proximity.rs"]
mod fmt_implicit_dispatch_proximity;
#[path = "fmt_option_branch_reach.rs"]
mod fmt_option_branch_reach;
#[path = "fmt_related_guidance.rs"]
mod fmt_related_guidance;
#[path = "focused_test_result.rs"]
mod focused_test_result;
#[path = "foreign_crate_call.rs"]
mod foreign_crate_call;
#[path = "forwarded_closure_helper.rs"]
mod forwarded_closure_helper;
#[path = "framework_oracle_limit.rs"]
mod framework_oracle_limit;
#[path = "free_call_return_pin.rs"]
mod free_call_return_pin;
#[path = "free_module_path_reach.rs"]
mod free_module_path_reach;
#[path = "full_path_same_name_type.rs"]
mod full_path_same_name_type;
#[path = "function_local_rival_method_22216.rs"]
mod function_local_rival_method_22216;
#[path = "fuzz_inprocess.rs"]
mod fuzz_inprocess;
#[path = "fuzz_panic_freedom.rs"]
mod fuzz_panic_freedom;
#[path = "fuzz_protocol_frames.rs"]
mod fuzz_protocol_frames;
