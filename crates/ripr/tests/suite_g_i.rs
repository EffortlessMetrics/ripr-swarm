//! One test program for many integration test files (#12914): other files whose names start with `g`, `h`, `i`.
//!
//! Each file below is a module here and is not built as its own program,
//! because `crates/ripr/Cargo.toml` lists it with `test = false`. Run one
//! file's tests with `cargo test -p ripr --test suite_g_i <file>::`.
//! `docs/TESTING.md` ("Integration test suites") says how to add a file
//! and which files stay their own program.

#![allow(clippy::duplicate_mod, reason = "each member mounts shared helpers")]

#[path = "gap_decision_ledger_json_schema.rs"]
mod gap_decision_ledger_json_schema;
#[path = "gap_ledger_summary_buckets.rs"]
mod gap_ledger_summary_buckets;
#[path = "gate_guidance_coverage_warnings.rs"]
mod gate_guidance_coverage_warnings;
#[path = "gate_history_shapes.rs"]
mod gate_history_shapes;
#[path = "gate_names_config_withheld.rs"]
mod gate_names_config_withheld;
#[path = "gate_repeated_input_flags.rs"]
mod gate_repeated_input_flags;
#[path = "gate_visible_only_warning.rs"]
mod gate_visible_only_warning;
#[path = "gated_doctest_unread.rs"]
mod gated_doctest_unread;
#[path = "generated_include_placement.rs"]
mod generated_include_placement;
#[path = "generator_header_skip.rs"]
mod generator_header_skip;
#[path = "generic_trait_dispatch_reach.rs"]
mod generic_trait_dispatch_reach;
#[path = "glob_beside_import_21773.rs"]
mod glob_beside_import_21773;
#[path = "glob_beside_std_prelude_21719.rs"]
mod glob_beside_std_prelude_21719;
#[path = "glob_call_identity.rs"]
mod glob_call_identity;
#[path = "glob_inside_macro.rs"]
mod glob_inside_macro;
#[path = "guard_return_closed_pin.rs"]
mod guard_return_closed_pin;
#[path = "guard_side_flip.rs"]
mod guard_side_flip;
#[path = "guarded_boundary_13037.rs"]
mod guarded_boundary_13037;
#[path = "guarded_boundary_18044.rs"]
mod guarded_boundary_18044;
#[path = "guarded_boundary_repo_seam.rs"]
mod guarded_boundary_repo_seam;
#[path = "guarded_disjunction_boundary.rs"]
mod guarded_disjunction_boundary;
#[path = "guarded_error_return_unentered.rs"]
mod guarded_error_return_unentered;
#[path = "guarded_side_effect_unentered.rs"]
mod guarded_side_effect_unentered;
#[path = "guarded_tail_same_value_pin.rs"]
mod guarded_tail_same_value_pin;
#[path = "help_json_schema.rs"]
mod help_json_schema;
#[path = "help_workspace_cleanup.rs"]
mod help_workspace_cleanup;
#[path = "helper_borne_method_entry.rs"]
mod helper_borne_method_entry;
#[path = "helper_boundary_callback_pairing_15777.rs"]
mod helper_boundary_callback_pairing_15777;
#[path = "helper_call_fold.rs"]
mod helper_call_fold;
#[path = "helper_chain_closure_shadow_19913.rs"]
mod helper_chain_closure_shadow_19913;
#[path = "helper_computed_expected_owner_pin.rs"]
mod helper_computed_expected_owner_pin;
#[path = "helper_expected_view_20422.rs"]
mod helper_expected_view_20422;
#[path = "helper_name_clash_test_target.rs"]
mod helper_name_clash_test_target;
#[path = "helper_oracle_confirmation.rs"]
mod helper_oracle_confirmation;
#[path = "helper_wrapper_reach.rs"]
mod helper_wrapper_reach;
#[path = "hidden_explain_shared_line.rs"]
mod hidden_explain_shared_line;
#[path = "hostile_repos.rs"]
mod hostile_repos;
#[path = "human_output_no_route_names.rs"]
mod human_output_no_route_names;
#[path = "immutable_candidate_falsifier.rs"]
mod immutable_candidate_falsifier;
#[path = "implicit_call_limit.rs"]
mod implicit_call_limit;
#[path = "include_limit_scope.rs"]
mod include_limit_scope;
#[path = "incomplete_diff_corpus.rs"]
mod incomplete_diff_corpus;
#[path = "indirect_owner_limit.rs"]
mod indirect_owner_limit;
#[path = "inert_nested_fn_owner_pin.rs"]
mod inert_nested_fn_owner_pin;
#[path = "infection_unknown_human_digest.rs"]
mod infection_unknown_human_digest;
#[path = "inherent_receiver_parsing_cost.rs"]
mod inherent_receiver_parsing_cost;
#[path = "inherited_config_reduced_build.rs"]
mod inherited_config_reduced_build;
#[path = "init_agents_block_smoke.rs"]
mod init_agents_block_smoke;
#[path = "init_preview_only_languages.rs"]
mod init_preview_only_languages;
#[path = "init_template_examples_parse.rs"]
mod init_template_examples_parse;
#[path = "inline_const_assertion_probe_family.rs"]
mod inline_const_assertion_probe_family;
#[path = "inline_receiver_bool_pin.rs"]
mod inline_receiver_bool_pin;
#[path = "inline_tail_if_qualified_pin_16968.rs"]
mod inline_tail_if_qualified_pin_16968;
#[path = "inline_tail_if_repeated_name_17463.rs"]
mod inline_tail_if_repeated_name_17463;
#[path = "inner_local_boundary_pairing_scope.rs"]
mod inner_local_boundary_pairing_scope;
#[path = "inserted_text_guard.rs"]
mod inserted_text_guard;
#[path = "installed_python_typescript_journeys.rs"]
mod installed_python_typescript_journeys;
#[path = "invisible_change.rs"]
mod invisible_change;
#[path = "invisible_change_let_bound_argument.rs"]
mod invisible_change_let_bound_argument;
#[path = "invisible_change_prose_mentions.rs"]
mod invisible_change_prose_mentions;
#[path = "invisible_change_repeated_local_argument.rs"]
mod invisible_change_repeated_local_argument;
#[path = "issue_22209_same_variant_routes.rs"]
mod issue_22209_same_variant_routes;
#[path = "iterator_adaptor_propagation.rs"]
mod iterator_adaptor_propagation;
#[path = "iterator_call_credit.rs"]
mod iterator_call_credit;
