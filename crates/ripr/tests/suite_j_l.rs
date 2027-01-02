//! One test program for many integration test files (#12914): other files whose names start with `j`, `k`, `l`.
//!
//! Each file below is a module here and is not built as its own program,
//! because `crates/ripr/Cargo.toml` lists it with `test = false`. Run one
//! file's tests with `cargo test -p ripr --test suite_j_l <file>::`.
//! `docs/TESTING.md` ("Integration test suites") says how to add a file
//! and which files stay their own program.

#![allow(clippy::duplicate_mod, reason = "each member mounts shared helpers")]

#[path = "join_macro_20595.rs"]
mod join_macro_20595;
#[path = "joined_handle_20595.rs"]
mod joined_handle_20595;
#[path = "json_artifact_encoding.rs"]
mod json_artifact_encoding;
#[path = "json_artifact_encoding_commands.rs"]
mod json_artifact_encoding_commands;
#[path = "json_compact_cli.rs"]
mod json_compact_cli;
#[path = "judged_uses_21404.rs"]
mod judged_uses_21404;
#[path = "kani_guard_transition_inputs.rs"]
mod kani_guard_transition_inputs;
#[path = "kani_proof_only_change.rs"]
mod kani_proof_only_change;
#[path = "kani_report_cli.rs"]
mod kani_report_cli;
#[path = "language_test_feature_gates.rs"]
mod language_test_feature_gates;
#[path = "let_bound_literal_rebound.rs"]
mod let_bound_literal_rebound;
#[path = "let_bound_lone_equality_pin.rs"]
mod let_bound_lone_equality_pin;
#[path = "let_bound_radix_boundary_input.rs"]
mod let_bound_radix_boundary_input;
#[path = "let_named_like_owner.rs"]
mod let_named_like_owner;
#[path = "let_read_on_changed_lines.rs"]
mod let_read_on_changed_lines;
#[path = "lib_root_outside_src_module_identity.rs"]
mod lib_root_outside_src_module_identity;
#[path = "lib_root_outside_src_repair_start.rs"]
mod lib_root_outside_src_repair_start;
#[path = "lib_test_false_credit.rs"]
mod lib_test_false_credit;
#[path = "library_example_check_diff.rs"]
mod library_example_check_diff;
#[path = "library_example_explain.rs"]
mod library_example_explain;
#[path = "library_example_render_json.rs"]
mod library_example_render_json;
#[path = "limit_moved_repair_start.rs"]
mod limit_moved_repair_start;
#[path = "linguist_attributes_scope.rs"]
mod linguist_attributes_scope;
#[path = "literal_arithmetic_observation.rs"]
mod literal_arithmetic_observation;
#[path = "literal_clamp_neither_version_pin.rs"]
mod literal_clamp_neither_version_pin;
#[path = "literal_condition_infection.rs"]
mod literal_condition_infection;
#[path = "literal_length_boundary.rs"]
mod literal_length_boundary;
#[path = "literal_only_assertion_credit.rs"]
mod literal_only_assertion_credit;
#[path = "literal_range_loop.rs"]
mod literal_range_loop;
#[path = "literal_row_honesty.rs"]
mod literal_row_honesty;
#[path = "literal_tail_fold.rs"]
mod literal_tail_fold;
#[path = "local_macro_assertion_expansion.rs"]
mod local_macro_assertion_expansion;
#[path = "local_macro_assertion_limit.rs"]
mod local_macro_assertion_limit;
#[path = "local_namesake_of_the_owner.rs"]
mod local_namesake_of_the_owner;
#[path = "local_snapshot_helper_limit.rs"]
mod local_snapshot_helper_limit;
#[path = "local_value_transfer_semantics.rs"]
mod local_value_transfer_semantics;
#[path = "long_skipped_paths.rs"]
mod long_skipped_paths;
#[path = "loop_accumulator_call_term.rs"]
mod loop_accumulator_call_term;
#[path = "loop_accumulator_pin.rs"]
mod loop_accumulator_pin;
#[path = "loop_bound_operand_wording.rs"]
mod loop_bound_operand_wording;
#[path = "loop_range_bound.rs"]
mod loop_range_bound;
#[path = "lossy_post_operation_pin.rs"]
mod lossy_post_operation_pin;
#[path = "lsp_exit_stops_git.rs"]
mod lsp_exit_stops_git;
#[path = "lsp_parent_death_watchdog.rs"]
mod lsp_parent_death_watchdog;
#[path = "lsp_seam_degradation_spawn.rs"]
mod lsp_seam_degradation_spawn;
