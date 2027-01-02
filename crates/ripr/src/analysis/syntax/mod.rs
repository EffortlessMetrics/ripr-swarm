mod adapter;
mod bolero;
mod closed_local_macros;
pub(crate) mod constant_items;
mod constant_return;
pub(crate) mod external_docs;
mod fn_cfg_gates;
pub(crate) mod fn_signature;
mod function_locals;
mod generated_owner_macros;
mod help_text;
pub(crate) mod lexical;
mod library_modules;
mod local_assertion_macros;
mod local_test_macros;
pub(crate) mod loop_accumulator;
mod macro_scope;
mod module_ancestors;
mod module_tree;
mod mut_parameter;
mod name_scope;
pub(crate) mod native_host_items;
mod nesting;
mod owner_pin;
mod parent_module_cfg_gate;
mod passthrough_item_macros;
mod pattern_pin;
mod proptest;
pub(crate) mod renamed_import;
mod returned_value;
pub(crate) mod scoped_binding;
mod tolerance_macro;
mod top_level_loads;
mod trybuild;
pub(crate) use bolero::bolero_profiles;
pub(crate) use proptest::proptest_expansions;
pub(crate) use trybuild::{TrybuildProfile, TrybuildSelection, trybuild_selections};
pub(crate) mod run_memo;
mod source_snapshot;
pub(crate) use constant_return::returns_only_a_literal;
pub(crate) use fn_cfg_gates::unestablished_cfg_gates_of_fn;
pub(crate) use help_text::line_is_help_text;
pub(crate) use module_ancestors::{
    declares_module_named, enclosing_module_files, enclosing_module_files_where,
};
pub(crate) use mut_parameter::mut_parameter_unwritten_at;
#[cfg(test)]
pub(crate) use owner_pin::COMPARISON_NESTED_MACROS;
pub(crate) use owner_pin::CORE_PRELUDE_MACROS;
pub(crate) use owner_pin::LEVELED_LOGGING_MACROS;
pub(crate) use owner_pin::TRUSTED_ATTRIBUTE_CRATES;
pub(crate) use owner_pin::attribute_ignores_test;
pub(crate) use owner_pin::cfg_if_module_name;
pub(crate) use owner_pin::debug_assert_eq_calls;
pub(crate) use owner_pin::dereferenced_identifier;
pub(crate) use owner_pin::earlier_macro_takes_binding;
pub(crate) use owner_pin::enable_process_assertion_readings;
pub(crate) use owner_pin::is_row_access;
pub(crate) use owner_pin::macro_binding_candidates;
pub(crate) use owner_pin::macro_binding_scan_needed;
pub(crate) use owner_pin::module_declaration_unestablished_gate;
pub(crate) use owner_pin::names_bound_in_literal_range_loops;
pub(crate) use owner_pin::table_binds_input_around;
pub(crate) use owner_pin::table_input_column_around;
#[cfg(test)]
pub(crate) use owner_pin::take_binding_free_index_count;
pub(crate) use owner_pin::unraw as unraw_identifier;
pub(crate) use owner_pin::{
    AssertionContextRefusal, EmptyVec, HelperLoan, MacroBindingCandidates, MacroBindingKind,
    MacroBindingSite, OwnerPinAssertions, PanicGuard, TRUSTED_MACRO_NAMES,
    attribute_settles_test_outcome, constant_table_call_column, constant_table_column,
    constant_table_column_around, direct_literal_call_column, eager_doctest_let_macros,
    empty_local_macro_invocation_ranges, empty_macro_binding_ambiguities, empty_vec_reference,
    err_return_guard_key, literal_root_macro_exports, local_empty_macro_names, macro_binding_scan,
    macro_call_is_statement, may_rebind_empty_vec, node_has_macro_escape, opaque_row_names,
    owner_pin_assertions, owner_pin_assertions_with_default_features, owner_reference_count,
    owner_reference_count_with_vec_argument, qualified_matches_paths, repeated_table_column,
    returns_leave_the_function, skipping_table_column, source_binds_value_name,
    source_declares_value_name, source_imported_claims_macros, standard_derive_names,
    supported_entry_item_context, supported_targeted_item_context, trusted_macro_binding_site_sets,
    trusted_macro_binding_sites, trusted_macro_binding_sites_in_context, use_rebinds_crate_name,
};
pub(crate) use owner_pin::{
    ClaimsMacroKind, block_expr_scope_executes, claims_macro_names, claims_payload_variant,
    decimal_u8, is_test_scoped_trusted_macro, literal_check_syntax, literal_owner_syntax,
    qualified_drop_in_root,
};
pub(crate) use owner_pin::{LiteralRangeInputs, literal_range_inputs_at};
pub(crate) use owner_pin::{names_workspace_package, trusted_macro_binding_site_sets_asking};
#[cfg(test)]
pub(crate) use owner_pin::{returns_leave_reads, returns_leave_the_function_uncached};
pub(crate) use pattern_pin::{PatternPins, pattern_pins};
pub(crate) use returned_value::item_level_fn_returns_a_value;
pub(crate) mod ra;

pub use adapter::{
    LexicalRustSyntaxAdapter, RaRustSyntaxAdapter, RustSyntaxAdapter, SyntaxNodeFact, TextRange,
};
pub(crate) use closed_local_macros::{
    closed_local_macros, closed_visible_macros, macro_input_declares,
};
pub(crate) use generated_owner_macros::{
    ExpandedOwnerMacro, changed_owner_tail, expand_owner_macro_at,
    expand_owner_macro_with_invocation, generated_owner_invocation_start,
    generated_owner_macro_template_span,
};
pub(crate) use library_modules::{LibraryFile, LibraryModulePath, library_module_paths};
pub(crate) use local_assertion_macros::{
    LocalMacroCall, MacroArm, local_macro_calls, local_macro_calls_many,
};
#[cfg(test)]
pub(crate) use local_test_macros::expand_local_test_macros;
pub(crate) use local_test_macros::{
    GeneratedTestPins, expand_local_test_macros_with, generated_test_pins,
};
pub(crate) use macro_scope::{
    ImportedMacros, MacroScope, SPLICED_LINES, first_macro_call, generator_calls, macro_scope,
    splice_imported_macros,
};
pub(crate) use module_tree::{
    RustModuleTreeEdge, RustModuleTreeScan, rust_module_tree_edges, rust_module_tree_scan,
};
pub(crate) use name_scope::{
    NameScope, NameScopes, UseBinding, expansion_declares_items, file_exports_a_std_macro,
    fn_call_has_local_binding, function_type_param_names, function_with_name_scopes,
    name_scope_for_file, name_scope_for_items, name_scopes_for_fn, use_item_bindings,
};
#[cfg(test)]
pub(crate) use nesting::nesting_parse_calls;
pub(crate) use nesting::{
    WordHasher, block_comment_only_lines, non_code_token_end, parse_clean_expression,
    parse_clean_source_file, parse_clean_source_file_memoized, rust_nesting_refusal,
    rust_source_has_syntax_error, share_parses, string_literal_continuation_lines,
};
pub(crate) use parent_module_cfg_gate::owner_gated_by_parent_mod_declarations;
pub(crate) use ra::awaited_wherever_named;
pub(crate) use ra::cfg_gated_statement_lines;
pub(crate) use ra::drop_in_assertion_leaf;
pub(crate) use ra::fn_name_binding_count_before;
pub(in crate::analysis) use ra::module_attributes_require_test;
#[cfg(test)]
pub(crate) use ra::production_owner_module_path;
pub(crate) use ra::rust_include_directives;
pub(in crate::analysis) use ra::text_as_read;
pub(crate) use ra::{
    EnclosingScopeKind, ForwardedCallbackParam, GovernedCfgTestModule, InvokedCallbackParam,
    LendableNames, ModuleItemScopes, ModuleStaticsByFn, block_module_declarations,
    call_making_closure_positions, closure_argument_positions, closure_argument_positions_many,
    enclosing_scopes, fn_name_binding_count, forwarded_callback_params, governed_cfg_test_modules,
    has_test_attribute, inline_unit_module_layout, invoked_callback_params,
    invoked_callback_params_many, lendable_names, macro_call_columns, module_item_scopes,
    module_path_targets, module_statics_by_fn, nested_module_path_literals,
    opaque_callable_param_names, param_never_mentioned, passes_call_making_closure,
    passes_call_making_closure_many, unconditionally_invoked_param_positions,
    unresolved_module_path_literals,
};
use ra::{every_mention_awaited, helper_defers_code};
pub(crate) use ra::{parser_oracles_for_function, parser_oracles_for_functions_many};
pub(crate) use source_snapshot::{
    ItemNesting, PatternBinders, RootShadow, SourceSnapshot, SourceSyntaxMemos, has_cfg_attr,
};
pub(crate) use tolerance_macro::{ToleranceCall, ToleranceOperand};
pub(crate) use top_level_loads::rust_unconditional_top_level_loads;
