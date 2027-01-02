//! One test program for many integration test files (#12914): other files whose names start with `q`, `r`.
//!
//! Each file below is a module here and is not built as its own program,
//! because `crates/ripr/Cargo.toml` lists it with `test = false`. Run one
//! file's tests with `cargo test -p ripr --test suite_q_r <file>::`.
//! `docs/TESTING.md` ("Integration test suites") says how to add a file
//! and which files stay their own program.

#![allow(clippy::duplicate_mod, reason = "each member mounts shared helpers")]

#[path = "qualified_foreign_receiver_annotation.rs"]
mod qualified_foreign_receiver_annotation;
#[path = "question_mark_side_flip.rs"]
mod question_mark_side_flip;
#[path = "quickcheck_returned_property.rs"]
mod quickcheck_returned_property;
#[path = "quiet_narration_guard.rs"]
mod quiet_narration_guard;
#[path = "range_bound_edit.rs"]
mod range_bound_edit;
#[path = "raw_error_next_step.rs"]
mod raw_error_next_step;
#[path = "readiness_agree.rs"]
mod readiness_agree;
#[path = "reads_owner_result_reveal_withhold_22216.rs"]
mod reads_owner_result_reveal_withhold_22216;
#[path = "rebound_assertion_root.rs"]
mod rebound_assertion_root;
#[path = "rebound_local_boundary_pairing.rs"]
mod rebound_local_boundary_pairing;
#[path = "receipt_cross_ref_advice.rs"]
mod receipt_cross_ref_advice;
#[path = "receipt_ledger_round_trip.rs"]
mod receipt_ledger_round_trip;
#[path = "receiver_constructor_boundary.rs"]
mod receiver_constructor_boundary;
#[path = "receiver_state_check.rs"]
mod receiver_state_check;
#[path = "receiver_unestablished_limit.rs"]
mod receiver_unestablished_limit;
#[path = "record_literal_argument_field_inputs.rs"]
mod record_literal_argument_field_inputs;
#[path = "recording_double_credit.rs"]
mod recording_double_credit;
#[path = "refusal_envelope_schemas.rs"]
mod refusal_envelope_schemas;
#[path = "refusal_next_step.rs"]
mod refusal_next_step;
#[path = "refusal_note_owner_identity.rs"]
mod refusal_note_owner_identity;
#[path = "refused_assertion_beside_weak_oracle.rs"]
mod refused_assertion_beside_weak_oracle;
#[path = "related_test_miss_conformance.rs"]
mod related_test_miss_conformance;
#[path = "related_window_near_owner.rs"]
mod related_window_near_owner;
#[path = "relative_root_custom_lib_path.rs"]
mod relative_root_custom_lib_path;
#[path = "removed_branch_whole_tail.rs"]
mod removed_branch_whole_tail;
#[path = "removed_field_declaration.rs"]
mod removed_field_declaration;
#[path = "removed_function_line_affinity.rs"]
mod removed_function_line_affinity;
#[path = "removed_line_above_tail_21972.rs"]
mod removed_line_above_tail_21972;
#[path = "renamed_library_import_root.rs"]
mod renamed_library_import_root;
#[path = "renamed_type_import_call.rs"]
mod renamed_type_import_call;
#[path = "repair_check_recommended_start.rs"]
mod repair_check_recommended_start;
#[path = "repair_infer_base.rs"]
mod repair_infer_base;
#[path = "repair_inline_anchor_label.rs"]
mod repair_inline_anchor_label;
#[path = "repair_layout_parity.rs"]
mod repair_layout_parity;
#[path = "repair_refused_production_edit_recovery.rs"]
mod repair_refused_production_edit_recovery;
#[path = "repair_start_gap_json_schema.rs"]
mod repair_start_gap_json_schema;
#[path = "repair_start_json_schema.rs"]
mod repair_start_json_schema;
#[path = "repo_badge_diff_first_preview.rs"]
mod repo_badge_diff_first_preview;
#[path = "repo_exposure_json_schema.rs"]
mod repo_exposure_json_schema;
#[path = "repo_exposure_summary_badge_parity.rs"]
mod repo_exposure_summary_badge_parity;
#[path = "repo_exposure_summary_json_schema.rs"]
mod repo_exposure_summary_json_schema;
#[path = "repo_scope_enclosing_mutants_skip.rs"]
mod repo_scope_enclosing_mutants_skip;
#[path = "repo_scope_mutants_skip.rs"]
mod repo_scope_mutants_skip;
#[path = "repo_seams_json_schema.rs"]
mod repo_seams_json_schema;
#[path = "report_writer_link_containment.rs"]
mod report_writer_link_containment;
#[path = "rerun_json_schema.rs"]
mod rerun_json_schema;
#[path = "resource_cost_trace.rs"]
mod resource_cost_trace;
#[path = "result_map_callback.rs"]
mod result_map_callback;
#[path = "return_diagnostic_confirmation.rs"]
mod return_diagnostic_confirmation;
#[path = "return_value_discarded_owner_value.rs"]
mod return_value_discarded_owner_value;
#[path = "return_value_proximity_constant_token.rs"]
mod return_value_proximity_constant_token;
#[path = "return_value_repair_start.rs"]
mod return_value_repair_start;
#[path = "returned_closure_pin.rs"]
mod returned_closure_pin;
#[path = "returned_comparison_boundary.rs"]
mod returned_comparison_boundary;
#[path = "returned_comparison_start.rs"]
mod returned_comparison_start;
#[path = "returned_element_field_pin.rs"]
mod returned_element_field_pin;
#[path = "returned_form_same_value_20956.rs"]
mod returned_form_same_value_20956;
#[path = "returned_render_buffer.rs"]
mod returned_render_buffer;
#[path = "review_moved_threshold_20561.rs"]
mod review_moved_threshold_20561;
#[path = "review_test_changes.rs"]
mod review_test_changes;
#[path = "rewrapped_statement.rs"]
mod rewrapped_statement;
#[path = "ripr_check_action.rs"]
mod ripr_check_action;
#[path = "rival_method_chain.rs"]
mod rival_method_chain;
#[path = "rival_name_boundary_input.rs"]
mod rival_name_boundary_input;
#[path = "root_glob_entry_reach.rs"]
mod root_glob_entry_reach;
#[path = "root_rebound_receiver.rs"]
mod root_rebound_receiver;
#[path = "root_type_rival_receiver.rs"]
mod root_type_rival_receiver;
#[path = "rstest_string_case_columns.rs"]
mod rstest_string_case_columns;
#[path = "rust_assertion_provider_macro_inventory.rs"]
mod rust_assertion_provider_macro_inventory;
#[path = "rust_body_glob_file_root_rival.rs"]
mod rust_body_glob_file_root_rival;
#[path = "rust_discovery_comments.rs"]
mod rust_discovery_comments;
#[path = "rust_generic_instantiation_receiver.rs"]
mod rust_generic_instantiation_receiver;
#[path = "rust_import_names_the_dependency.rs"]
mod rust_import_names_the_dependency;
#[path = "rust_include_compilation_unit.rs"]
mod rust_include_compilation_unit;
#[path = "rust_inner_closure_exit.rs"]
mod rust_inner_closure_exit;
#[path = "rust_local_named_like_callee.rs"]
mod rust_local_named_like_callee;
#[path = "rust_macro_crate_scope.rs"]
mod rust_macro_crate_scope;
#[path = "rust_macro_use_audited_crate.rs"]
mod rust_macro_use_audited_crate;
#[path = "rust_moved_item.rs"]
mod rust_moved_item;
#[path = "rust_moved_module.rs"]
mod rust_moved_module;
#[path = "rust_named_scope_literal_mount.rs"]
mod rust_named_scope_literal_mount;
#[path = "rust_names_a_member_type.rs"]
mod rust_names_a_member_type;
#[path = "rust_only_pipeline_outcome.rs"]
mod rust_only_pipeline_outcome;
#[path = "rust_owner_named_like_its_method.rs"]
mod rust_owner_named_like_its_method;
#[path = "rust_path_to_standard_macro.rs"]
mod rust_path_to_standard_macro;
#[path = "rust_relational_boundary_earlier_return.rs"]
mod rust_relational_boundary_earlier_return;
#[path = "rust_root_item.rs"]
mod rust_root_item;
#[path = "rust_second_crate_type.rs"]
mod rust_second_crate_type;
#[path = "rust_shared_method_name.rs"]
mod rust_shared_method_name;
#[path = "rust_trait_default_override_receivers.rs"]
mod rust_trait_default_override_receivers;
#[path = "rust_trait_default_test_double_override.rs"]
mod rust_trait_default_test_double_override;
#[path = "rust_two_reexports.rs"]
mod rust_two_reexports;
#[path = "rust_unchanged_code_line_edits.rs"]
mod rust_unchanged_code_line_edits;
#[path = "rust_use_of_another_glob.rs"]
mod rust_use_of_another_glob;
