//! One test program for many integration test files (#12914): other files whose names start with `c`.
//!
//! Each file below is a module here and is not built as its own program,
//! because `crates/ripr/Cargo.toml` lists it with `test = false`. Run one
//! file's tests with `cargo test -p ripr --test suite_c <file>::`.
//! `docs/TESTING.md` ("Integration test suites") says how to add a file
//! and which files stay their own program.

#![allow(clippy::duplicate_mod, reason = "each member mounts shared helpers")]

#[path = "cache_clear_safety.rs"]
mod cache_clear_safety;
#[path = "cache_differential.rs"]
mod cache_differential;
#[path = "cache_dir_is_a_file.rs"]
mod cache_dir_is_a_file;
#[path = "cache_entry_fifos.rs"]
mod cache_entry_fifos;
#[path = "cache_export_json_schema.rs"]
mod cache_export_json_schema;
#[path = "call_budget_limit.rs"]
mod call_budget_limit;
#[path = "call_budget_repo_exposure.rs"]
mod call_budget_repo_exposure;
#[path = "call_budget_slice_positive.rs"]
mod call_budget_slice_positive;
#[path = "call_built_input_owner_call_site.rs"]
mod call_built_input_owner_call_site;
#[path = "caller_loop_selector_limit.rs"]
mod caller_loop_selector_limit;
#[path = "capabilities_command.rs"]
mod capabilities_command;
#[path = "capped_findings_review_scope.rs"]
mod capped_findings_review_scope;
#[path = "cargo_config_fifos.rs"]
mod cargo_config_fifos;
#[path = "causal_delta_fixture.rs"]
mod causal_delta_fixture;
#[path = "causal_delta_unknown.rs"]
mod causal_delta_unknown;
#[path = "cfg_attr_factory_receiver.rs"]
mod cfg_attr_factory_receiver;
#[path = "cfg_disabled_module_mount.rs"]
mod cfg_disabled_module_mount;
#[path = "cfg_exclusive_alternative_links.rs"]
mod cfg_exclusive_alternative_links;
#[path = "changed_constant_reader.rs"]
mod changed_constant_reader;
#[path = "changed_field_no_test_reads.rs"]
mod changed_field_no_test_reads;
#[path = "changed_line_branch_16524.rs"]
mod changed_line_branch_16524;
#[path = "check_agent_repair_route_agree.rs"]
mod check_agent_repair_route_agree;
#[path = "check_boundary_value_elision.rs"]
mod check_boundary_value_elision;
#[path = "check_cold_progress_timing.rs"]
mod check_cold_progress_timing;
#[path = "check_conflicted_merge.rs"]
mod check_conflicted_merge;
#[path = "check_dead_end_routes.rs"]
mod check_dead_end_routes;
#[path = "check_deletion_only_scope_17931.rs"]
mod check_deletion_only_scope_17931;
#[path = "check_file_fact_cache_verbose.rs"]
mod check_file_fact_cache_verbose;
#[path = "check_findings_language_identity.rs"]
mod check_findings_language_identity;
#[path = "check_first_run_ignore_hint.rs"]
mod check_first_run_ignore_hint;
#[path = "check_gate_same_line_calls.rs"]
mod check_gate_same_line_calls;
#[path = "check_guidance_parity.rs"]
mod check_guidance_parity;
#[path = "check_helper_argument_pins.rs"]
mod check_helper_argument_pins;
#[path = "check_infection_literal_elision.rs"]
mod check_infection_literal_elision;
#[path = "check_not_analyzed_note_pointer.rs"]
mod check_not_analyzed_note_pointer;
#[path = "check_repair_agree.rs"]
mod check_repair_agree;
#[path = "check_repeated_input_flags.rs"]
mod check_repeated_input_flags;
#[path = "check_skipped_closer_project_note.rs"]
mod check_skipped_closer_project_note;
#[path = "check_to_gate_chain.rs"]
mod check_to_gate_chain;
#[path = "checkout_anchored_locations.rs"]
mod checkout_anchored_locations;
#[path = "ci_summary_code_span_breakout.rs"]
mod ci_summary_code_span_breakout;
#[path = "clamp_limit_repair.rs"]
mod clamp_limit_repair;
#[path = "cli_error_message_snapshots.rs"]
mod cli_error_message_snapshots;
#[path = "cli_exit_code_contract.rs"]
mod cli_exit_code_contract;
#[path = "cli_help_hierarchy.rs"]
mod cli_help_hierarchy;
#[path = "cli_help_json_flags.rs"]
mod cli_help_json_flags;
#[path = "cli_help_json_values.rs"]
mod cli_help_json_values;
#[path = "cli_progress.rs"]
mod cli_progress;
#[path = "cli_reference_doc.rs"]
mod cli_reference_doc;
#[path = "clone_field_whole_equality.rs"]
mod clone_field_whole_equality;
#[path = "closed_reader_mixed_versions.rs"]
mod closed_reader_mixed_versions;
#[path = "closure_literal_row_tables.rs"]
mod closure_literal_row_tables;
#[path = "collapsed_owner_operand.rs"]
mod collapsed_owner_operand;
#[path = "collection_out_parameter_repair.rs"]
mod collection_out_parameter_repair;
#[path = "collection_read_non_discriminating.rs"]
mod collection_read_non_discriminating;
#[path = "committed_config_reads.rs"]
mod committed_config_reads;
#[path = "committed_name_only_test_target.rs"]
mod committed_name_only_test_target;
#[path = "compile_error_probe_family.rs"]
mod compile_error_probe_family;
#[path = "completions_command.rs"]
mod completions_command;
#[path = "compound_assign_verify_15274.rs"]
mod compound_assign_verify_15274;
#[path = "compound_predicate_boundary.rs"]
mod compound_predicate_boundary;
#[path = "computed_arm_input.rs"]
mod computed_arm_input;
#[path = "computed_behind_local_23087.rs"]
mod computed_behind_local_23087;
#[path = "computed_edge_argument_fold.rs"]
mod computed_edge_argument_fold;
#[path = "computed_return_tail_13037.rs"]
mod computed_return_tail_13037;
#[path = "computed_return_tail_crate_qualified.rs"]
mod computed_return_tail_crate_qualified;
#[path = "concat_literal_return.rs"]
mod concat_literal_return;
#[path = "concrete_bang_conditional_workspace.rs"]
mod concrete_bang_conditional_workspace;
#[path = "condition_granularity.rs"]
mod condition_granularity;
#[path = "config_inert_language_sections.rs"]
mod config_inert_language_sections;
#[path = "config_link_escape_refusal.rs"]
mod config_link_escape_refusal;
#[path = "config_perl_producer_language_list.rs"]
mod config_perl_producer_language_list;
#[path = "config_refusal_next_step.rs"]
mod config_refusal_next_step;
#[path = "config_show_result_settings.rs"]
mod config_show_result_settings;
#[path = "config_unquoted_value_hint.rs"]
mod config_unquoted_value_hint;
#[path = "config_validate_all_errors.rs"]
mod config_validate_all_errors;
#[path = "config_validate_workspace_root.rs"]
mod config_validate_workspace_root;
#[path = "configured_base_ref.rs"]
mod configured_base_ref;
#[path = "const_expectation_self_credit.rs"]
mod const_expectation_self_credit;
#[path = "const_initializer_depth.rs"]
mod const_initializer_depth;
#[path = "const_reader_repair_start.rs"]
mod const_reader_repair_start;
#[path = "constant_body_pin.rs"]
mod constant_body_pin;
#[path = "constant_side_check.rs"]
mod constant_side_check;
#[path = "constant_tail_cfg_twin.rs"]
mod constant_tail_cfg_twin;
#[path = "constant_tail_propagation.rs"]
mod constant_tail_propagation;
#[path = "constructor_cochange_invisibility_22396.rs"]
mod constructor_cochange_invisibility_22396;
#[path = "context_json_schema.rs"]
mod context_json_schema;
#[path = "context_packet_totals.rs"]
mod context_packet_totals;
#[path = "converted_exit_receiver.rs"]
mod converted_exit_receiver;
#[path = "crate_alias_inline_owner.rs"]
mod crate_alias_inline_owner;
#[path = "crate_macro_reach.rs"]
mod crate_macro_reach;
#[path = "crate_private_owner.rs"]
mod crate_private_owner;
#[path = "crate_qualified_entry_reach.rs"]
mod crate_qualified_entry_reach;
#[path = "crate_qualified_free_call_pin.rs"]
mod crate_qualified_free_call_pin;
#[path = "crlf_checkout_parity.rs"]
mod crlf_checkout_parity;
#[path = "cross_crate_reach.rs"]
mod cross_crate_reach;
#[path = "cross_file_assertion_macro_limit.rs"]
mod cross_file_assertion_macro_limit;
#[path = "cross_package_wrapper_reach.rs"]
mod cross_package_wrapper_reach;
#[path = "custom_lib_path_module_identity.rs"]
mod custom_lib_path_module_identity;
