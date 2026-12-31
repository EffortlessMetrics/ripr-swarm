//! One test program for many integration test files (#12914): other files whose names start with `m`.
//!
//! Each file below is a module here and is not built as its own program,
//! because `crates/ripr/Cargo.toml` lists it with `test = false`. Run one
//! file's tests with `cargo test -p ripr --test suite_m <file>::`.
//! `docs/TESTING.md` ("Integration test suites") says how to add a file
//! and which files stay their own program.

#![allow(clippy::duplicate_mod, reason = "each member mounts shared helpers")]

#[path = "macro_argument_21779.rs"]
mod macro_argument_21779;
#[path = "macro_argument_item_shadow.rs"]
mod macro_argument_item_shadow;
#[path = "macro_argument_let_shadow.rs"]
mod macro_argument_let_shadow;
#[path = "macro_emitted_owner_name.rs"]
mod macro_emitted_owner_name;
#[path = "macro_generated_tests.rs"]
mod macro_generated_tests;
#[path = "macro_held_owner_call.rs"]
mod macro_held_owner_call;
#[path = "macro_imported_tests.rs"]
mod macro_imported_tests;
#[path = "macro_use_workspace_crate.rs"]
mod macro_use_workspace_crate;
#[path = "main_rs_harness_less_credit.rs"]
mod main_rs_harness_less_credit;
#[path = "masked_return_unpaired_22257.rs"]
mod masked_return_unpaired_22257;
#[path = "masked_wrapper_operand.rs"]
mod masked_wrapper_operand;
#[path = "match_arm_after_guard_22773.rs"]
mod match_arm_after_guard_22773;
#[path = "match_arm_assert_admission.rs"]
mod match_arm_assert_admission;
#[path = "match_arm_bare_input_constant.rs"]
mod match_arm_bare_input_constant;
#[path = "match_arm_deref_scrutinee.rs"]
mod match_arm_deref_scrutinee;
#[path = "match_arm_geometry.rs"]
mod match_arm_geometry;
#[path = "match_arm_held_in_local_21775.rs"]
mod match_arm_held_in_local_21775;
#[path = "match_arm_helper_selection.rs"]
mod match_arm_helper_selection;
#[path = "match_arm_method_call_forms.rs"]
mod match_arm_method_call_forms;
#[path = "match_arm_pattern_identity.rs"]
mod match_arm_pattern_identity;
#[path = "match_arm_proximity_flip.rs"]
mod match_arm_proximity_flip;
#[path = "match_arm_renamed_assertion_crate.rs"]
mod match_arm_renamed_assertion_crate;
#[path = "match_arm_table_selection.rs"]
mod match_arm_table_selection;
#[path = "match_arm_tuple_derived_local.rs"]
mod match_arm_tuple_derived_local;
#[path = "match_arm_tuple_identity.rs"]
mod match_arm_tuple_identity;
#[path = "match_arm_tuple_nested_namespace.rs"]
mod match_arm_tuple_nested_namespace;
#[path = "match_arm_tuple_same_file_namespace.rs"]
mod match_arm_tuple_same_file_namespace;
#[path = "match_arm_two_arrow_line.rs"]
mod match_arm_two_arrow_line;
#[path = "match_arm_uncased_variant.rs"]
mod match_arm_uncased_variant;
#[path = "match_arm_unselected_identity.rs"]
mod match_arm_unselected_identity;
#[path = "match_arm_unselected_next_step.rs"]
mod match_arm_unselected_next_step;
#[path = "match_arm_value.rs"]
mod match_arm_value;
#[path = "match_arm_wrapped_result_selection.rs"]
mod match_arm_wrapped_result_selection;
#[path = "match_guard_edit.rs"]
mod match_guard_edit;
#[path = "matches_eligibility.rs"]
mod matches_eligibility;
#[path = "mcp_cli_repair_parity.rs"]
mod mcp_cli_repair_parity;
#[path = "mcp_refresh_work_budget.rs"]
mod mcp_refresh_work_budget;
#[path = "mcp_sdk.rs"]
mod mcp_sdk;
#[path = "mcp_stdio.rs"]
mod mcp_stdio;
#[path = "mcp_workspace_config.rs"]
mod mcp_workspace_config;
#[path = "member_glob_beside_file.rs"]
mod member_glob_beside_file;
#[path = "member_reexport_owner_call.rs"]
mod member_reexport_owner_call;
#[path = "member_relative_reexport.rs"]
mod member_relative_reexport;
#[path = "metamorphic_relations.rs"]
mod metamorphic_relations;
#[path = "method_constant_boundary.rs"]
mod method_constant_boundary;
#[path = "method_entry_shared_name_reach.rs"]
mod method_entry_shared_name_reach;
#[path = "method_field_assignment_read.rs"]
mod method_field_assignment_read;
#[path = "method_hop_field_read_activation.rs"]
mod method_hop_field_read_activation;
#[path = "method_hop_relations.rs"]
mod method_hop_relations;
#[path = "mixed_macro_reach.rs"]
mod mixed_macro_reach;
#[path = "module_qualified_hop_forwarding.rs"]
mod module_qualified_hop_forwarding;
#[path = "moved_card_commands_20561.rs"]
mod moved_card_commands_20561;
#[path = "multi_file_integration_crate.rs"]
mod multi_file_integration_crate;
#[path = "multi_line_use_entry_probe.rs"]
mod multi_line_use_entry_probe;
#[path = "mut_parameter_boundary.rs"]
mod mut_parameter_boundary;
#[path = "mutants_skip_owner_opt_out.rs"]
mod mutants_skip_owner_opt_out;
