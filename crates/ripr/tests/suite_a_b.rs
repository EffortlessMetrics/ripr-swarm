//! One test program for many integration test files (#12914): other files whose names start with `a`, `b`.
//!
//! Each file below is a module here and is not built as its own program,
//! because `crates/ripr/Cargo.toml` lists it with `test = false`. Run one
//! file's tests with `cargo test -p ripr --test suite_a_b <file>::`.
//! `docs/TESTING.md` ("Integration test suites") says how to add a file
//! and which files stay their own program.

#![allow(clippy::duplicate_mod, reason = "each member mounts shared helpers")]

#[path = "actix_async_test_attribute.rs"]
mod actix_async_test_attribute;
#[path = "added_field_read_owner.rs"]
mod added_field_read_owner;
#[path = "added_module_owner.rs"]
mod added_module_owner;
#[path = "after_phase_check_reading.rs"]
mod after_phase_check_reading;
#[path = "agent_command_journey.rs"]
mod agent_command_journey;
#[path = "agent_compact_navigation.rs"]
mod agent_compact_navigation;
#[path = "agent_packet_json_schema.rs"]
mod agent_packet_json_schema;
#[path = "agent_receipt_json_schema.rs"]
mod agent_receipt_json_schema;
#[path = "agent_static_trace_limit.rs"]
mod agent_static_trace_limit;
#[path = "agent_status_json_schema.rs"]
mod agent_status_json_schema;
#[path = "agent_stub_at_disclosure.rs"]
mod agent_stub_at_disclosure;
#[path = "agent_stub_compiles.rs"]
mod agent_stub_compiles;
#[path = "agent_unreferenced_owner_gap.rs"]
mod agent_unreferenced_owner_gap;
#[path = "agent_verify_json_schema.rs"]
mod agent_verify_json_schema;
#[path = "agentic_bench_agent.rs"]
mod agentic_bench_agent;
#[path = "agentic_bench_cage.rs"]
mod agentic_bench_cage;
#[path = "agentic_bench_lsp.rs"]
mod agentic_bench_lsp;
#[path = "agentic_bench_mcp.rs"]
mod agentic_bench_mcp;
#[path = "agentic_bench_provider.rs"]
mod agentic_bench_provider;
#[path = "aggregate_binding_return.rs"]
mod aggregate_binding_return;
#[path = "agreeing_pushed_payload.rs"]
mod agreeing_pushed_payload;
#[path = "arm_of_returned_variant_21796.rs"]
mod arm_of_returned_variant_21796;
#[path = "array_row_argument_step.rs"]
mod array_row_argument_step;
#[path = "artifact_reuse_properties.rs"]
mod artifact_reuse_properties;
#[path = "assert_ready_20595.rs"]
mod assert_ready_20595;
#[path = "asserted_error_next_step.rs"]
mod asserted_error_next_step;
#[path = "assertion_block_depth.rs"]
mod assertion_block_depth;
#[path = "assertion_helper_credit.rs"]
mod assertion_helper_credit;
#[path = "assertion_local_scope_20189.rs"]
mod assertion_local_scope_20189;
#[path = "assertion_refusal_miss_split.rs"]
mod assertion_refusal_miss_split;
#[path = "assoc_fn_entry_chain_reach.rs"]
mod assoc_fn_entry_chain_reach;
#[path = "associated_call_beside_owner.rs"]
mod associated_call_beside_owner;
#[path = "associated_type_name_receiver.rs"]
mod associated_type_name_receiver;
#[path = "async_hop_inherent_owner.rs"]
mod async_hop_inherent_owner;
#[path = "attempt_file_fifos.rs"]
mod attempt_file_fifos;
#[path = "awaited_async_test_helper.rs"]
mod awaited_async_test_helper;
#[path = "awaited_matches_pin.rs"]
mod awaited_matches_pin;
#[path = "backslash_file_name_repair_route.rs"]
mod backslash_file_name_repair_route;
#[path = "badge_json_schema.rs"]
mod badge_json_schema;
#[path = "base_owner_cfg_gates.rs"]
mod base_owner_cfg_gates;
#[path = "baseline_edited_by_change.rs"]
mod baseline_edited_by_change;
#[path = "baseline_owner_opt_out.rs"]
mod baseline_owner_opt_out;
#[path = "baseline_unresolved_omissions.rs"]
mod baseline_unresolved_omissions;
#[path = "baseline_update_config_error.rs"]
mod baseline_update_config_error;
#[path = "binary_main_next_step.rs"]
mod binary_main_next_step;
#[path = "bitflags_trait_receiver.rs"]
mod bitflags_trait_receiver;
#[path = "bitwise_or_return_pin.rs"]
mod bitwise_or_return_pin;
#[path = "block_on_async_block_assertions.rs"]
mod block_on_async_block_assertions;
#[path = "block_on_async_block_typed_receiver_reach.rs"]
mod block_on_async_block_typed_receiver_reach;
#[path = "block_path_mod_libtest_credit.rs"]
mod block_path_mod_libtest_credit;
#[path = "block_tail_owner_call.rs"]
mod block_tail_owner_call;
#[path = "block_value_item_owner_name.rs"]
mod block_value_item_owner_name;
#[path = "bool_assertion_of_parsed_value.rs"]
mod bool_assertion_of_parsed_value;
#[path = "bool_guard_exact_pin.rs"]
mod bool_guard_exact_pin;
#[path = "bool_owner_next_step.rs"]
mod bool_owner_next_step;
#[path = "bool_truth_table_infection.rs"]
mod bool_truth_table_infection;
#[path = "both_versions_failure_21553.rs"]
mod both_versions_failure_21553;
#[path = "boundary_weak_oracle_owning_test.rs"]
mod boundary_weak_oracle_owning_test;
#[path = "branch_seam_crate_qualified_20682.rs"]
mod branch_seam_crate_qualified_20682;
#[path = "broken_manifest_limitation.rs"]
mod broken_manifest_limitation;
#[path = "broken_rust_file_first_step.rs"]
mod broken_rust_file_first_step;
#[path = "build_env_macro_in_test.rs"]
mod build_env_macro_in_test;
#[path = "build_fixed_early_return.rs"]
mod build_fixed_early_return;
#[path = "builder_default_override.rs"]
mod builder_default_override;
#[path = "built_expected_text_21724.rs"]
mod built_expected_text_21724;
#[path = "byte_peek_assertion.rs"]
mod byte_peek_assertion;
