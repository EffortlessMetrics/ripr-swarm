//! One test program for many integration test files (#12914): other files whose names start with `n`, `o`, `p`.
//!
//! Each file below is a module here and is not built as its own program,
//! because `crates/ripr/Cargo.toml` lists it with `test = false`. Run one
//! file's tests with `cargo test -p ripr --test suite_n_p <file>::`.
//! `docs/TESTING.md` ("Integration test suites") says how to add a file
//! and which files stay their own program.

#![allow(clippy::duplicate_mod, reason = "each member mounts shared helpers")]

#[path = "name_only_related_test_miss.rs"]
mod name_only_related_test_miss;
#[path = "namesake_method_delegation.rs"]
mod namesake_method_delegation;
#[path = "native_host_compiled_out_items.rs"]
mod native_host_compiled_out_items;
#[path = "native_host_test_gate.rs"]
mod native_host_test_gate;
#[path = "nested_block_statement_family.rs"]
mod nested_block_statement_family;
#[path = "nested_cargo_root_repair_start.rs"]
mod nested_cargo_root_repair_start;
#[path = "nested_root_outside_changes.rs"]
mod nested_root_outside_changes;
#[path = "nested_workspace_package_identity.rs"]
mod nested_workspace_package_identity;
#[path = "neutral_state_operand_pin.rs"]
mod neutral_state_operand_pin;
#[path = "new_test_proposal_attempt.rs"]
mod new_test_proposal_attempt;
#[path = "next_action_conformance.rs"]
mod next_action_conformance;
#[path = "no_implicit_prelude_module.rs"]
mod no_implicit_prelude_module;
#[path = "no_rust_diff_reads_no_rust.rs"]
mod no_rust_diff_reads_no_rust;
#[path = "no_tests_message_gating_21966.rs"]
mod no_tests_message_gating_21966;
#[path = "non_ascii_called_path_check.rs"]
mod non_ascii_called_path_check;
#[path = "non_ascii_identifier_check.rs"]
mod non_ascii_identifier_check;
#[path = "non_git_root_routes.rs"]
mod non_git_root_routes;
#[path = "not_feature_cfg_twin.rs"]
mod not_feature_cfg_twin;
#[path = "npm_consumer.rs"]
mod npm_consumer;
#[path = "observation_wording_python_literals.rs"]
mod observation_wording_python_literals;
#[path = "observation_wording_source_literals.rs"]
mod observation_wording_source_literals;
#[path = "old_value_returned.rs"]
mod old_value_returned;
#[path = "one_hop_field_projection.rs"]
mod one_hop_field_projection;
#[path = "operand_callee_identity.rs"]
mod operand_callee_identity;
#[path = "operand_whitespace.rs"]
mod operand_whitespace;
#[path = "operator_call_credit.rs"]
mod operator_call_credit;
#[path = "orphan_src_file_owner_pin.rs"]
mod orphan_src_file_owner_pin;
#[path = "other_receiver_method.rs"]
mod other_receiver_method;
#[path = "out_parameter_oracle.rs"]
mod out_parameter_oracle;
#[path = "output_determinism.rs"]
mod output_determinism;
#[path = "output_for_named_scope_test_crate.rs"]
mod output_for_named_scope_test_crate;
#[path = "output_names_input_refusal.rs"]
mod output_names_input_refusal;
#[path = "output_profile_properties.rs"]
mod output_profile_properties;
#[path = "outside_target_haystack.rs"]
mod outside_target_haystack;
#[path = "overwritten_local_boundary_pairing.rs"]
mod overwritten_local_boundary_pairing;
#[path = "own_crate_test_helper_hop.rs"]
mod own_crate_test_helper_hop;
#[path = "own_test_harness.rs"]
mod own_test_harness;
#[path = "owner_call_input_separation.rs"]
mod owner_call_input_separation;
#[path = "owner_module_constant.rs"]
mod owner_module_constant;
#[path = "owner_pin_execution.rs"]
mod owner_pin_execution;
#[path = "owner_pin_helper_wrapped_call.rs"]
mod owner_pin_helper_wrapped_call;
#[path = "owner_pin_named_expected.rs"]
mod owner_pin_named_expected;
#[path = "owner_result_binding_rebinding.rs"]
mod owner_result_binding_rebinding;
#[path = "owner_result_field_unicode_receiver.rs"]
mod owner_result_field_unicode_receiver;
#[path = "owner_result_match_arm_assertion.rs"]
mod owner_result_match_arm_assertion;
#[path = "owner_selected_expected.rs"]
mod owner_selected_expected;
#[path = "owner_value_masked_helper_and_if_condition.rs"]
mod owner_value_masked_helper_and_if_condition;
#[path = "package_listed_as_its_own_dev_dependency.rs"]
mod package_listed_as_its_own_dev_dependency;
#[path = "packaged_repair_parity.rs"]
mod packaged_repair_parity;
#[path = "parent_tuple_struct_import.rs"]
mod parent_tuple_struct_import;
#[path = "parse_call_credit.rs"]
mod parse_call_credit;
#[path = "parser_assertion_provenance.rs"]
mod parser_assertion_provenance;
#[path = "parser_declined_baseline_native.rs"]
mod parser_declined_baseline_native;
#[path = "part_read_21523.rs"]
mod part_read_21523;
#[path = "partialeq_assert_dispatch.rs"]
mod partialeq_assert_dispatch;
#[path = "path_include_test_loader.rs"]
mod path_include_test_loader;
#[path = "path_module_outside_src.rs"]
mod path_module_outside_src;
#[path = "perl_managed_producer.rs"]
mod perl_managed_producer;
#[path = "perl_two_binary_harness.rs"]
mod perl_two_binary_harness;
#[path = "pilot_configured_off_start.rs"]
mod pilot_configured_off_start;
#[path = "pilot_missing_changed_files.rs"]
mod pilot_missing_changed_files;
#[path = "pilot_report_link_containment.rs"]
mod pilot_report_link_containment;
#[path = "pilot_subdirectory_scope.rs"]
mod pilot_subdirectory_scope;
#[path = "pinned_shape_limit.rs"]
mod pinned_shape_limit;
#[path = "placeholder_note_reads.rs"]
mod placeholder_note_reads;
#[path = "plus_refused_summary.rs"]
mod plus_refused_summary;
#[path = "policy_dates_exist.rs"]
mod policy_dates_exist;
#[path = "portable_consumer_packet.rs"]
mod portable_consumer_packet;
#[path = "portable_consumer_paths.rs"]
mod portable_consumer_paths;
#[path = "pr_evidence_canonical_snapshot.rs"]
mod pr_evidence_canonical_snapshot;
#[path = "pr_evidence_ledger_json_schema.rs"]
mod pr_evidence_ledger_json_schema;
#[path = "pr_ledger_receipt_state.rs"]
mod pr_ledger_receipt_state;
#[path = "pre_commit_hook_manifest.rs"]
mod pre_commit_hook_manifest;
#[path = "predicate_assert_run_context.rs"]
mod predicate_assert_run_context;
#[path = "predicate_async_wrapper_masked.rs"]
mod predicate_async_wrapper_masked;
#[path = "predicate_constant_assertion.rs"]
mod predicate_constant_assertion;
#[path = "predicate_owner_value_masked.rs"]
mod predicate_owner_value_masked;
#[path = "predicate_record_field_masked.rs"]
mod predicate_record_field_masked;
#[path = "preview_language_diff_reads_no_rust.rs"]
mod preview_language_diff_reads_no_rust;
#[path = "printed_error_message.rs"]
mod printed_error_message;
#[path = "private_inherent_receiver.rs"]
mod private_inherent_receiver;
#[path = "private_rename.rs"]
mod private_rename;
#[path = "probe_read_trace.rs"]
mod probe_read_trace;
#[path = "proc_macro_no_static_path.rs"]
mod proc_macro_no_static_path;
#[path = "process_lifetime_bind_call_sites.rs"]
mod process_lifetime_bind_call_sites;
#[path = "program_run_by_tests.rs"]
mod program_run_by_tests;
#[path = "proof_harness_limit.rs"]
mod proof_harness_limit;
#[path = "property_macro_quarantine.rs"]
mod property_macro_quarantine;
#[path = "property_macro_wrapper.rs"]
mod property_macro_wrapper;
#[path = "proposal_only_repair_start.rs"]
mod proposal_only_repair_start;
#[path = "provider_contract_git_tree_identity.rs"]
mod provider_contract_git_tree_identity;
#[path = "proximity_oracle_credit.rs"]
mod proximity_oracle_credit;
#[path = "pub_api_method_entry_reach.rs"]
mod pub_api_method_entry_reach;
#[path = "push_line_expression_parse.rs"]
mod push_line_expression_parse;
