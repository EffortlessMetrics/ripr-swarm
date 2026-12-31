//! TypeScript preview adapter.
//!
//! See `docs/specs/RIPR-SPEC-0027-typescript-preview-static-facts.md` and
//! `docs/adr/0008-typescript-parser-substrate.md`.
//!
//! Split from a monolithic 9497-line file for maintainability.
//! The only public API of this module is `TypeScriptAdapter`.

use super::super::diff::lines_look_alike;
pub(crate) use super::super::{
    AnalysisOptions, diff::ChangedFile, fingerprint_probe_id, normalize_expression,
};
// `probes` is a private module of `crate::analysis`; import it so submodules
// can call `probes::expected_sinks` / `probes::required_oracles` via `super::probes`.
use super::read_limit_disclosure::bounded_read_limit_limitations;
pub(crate) use super::{
    LanguageAdapter, LanguageDiffResult, LanguageId, LanguageRepoResult, PreviewFactCacheStats,
    RepoCapFired, RepoFileAccounting, RepoLimitingStage, route,
};
pub(super) use crate::analysis::probes;
pub(crate) use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};
pub(crate) use crate::config::{
    OraclePolicy, is_detectable_excluded_typescript_path, is_detectable_generated_typescript_path,
    is_typescript_dir_pruned_from_discovery,
};
pub(crate) use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, ExposureClass, Finding,
    LanguageId as DomainLanguageId, LanguageStatus, MissingDiscriminatorFact, OracleKind,
    OracleStrength, OwnerKind, Probe, ProbeFamily, RelatedTest, RevealEvidence, RiprEvidence,
    SourceLocation, StageEvidence, StageState, StaticLimitKind, StopReason, SymbolId,
};
pub(crate) use crate::domain::{FlowSinkFact, FlowSinkKind};
pub(crate) use oxc_allocator::Allocator;
pub(crate) use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, BindingPattern, Class, ClassElement, Declaration,
    ExportDefaultDeclarationKind, Expression, FormalParameters, Function,
    ImportDeclarationSpecifier, ImportOrExportKind, MethodDefinition, ModuleExportName,
    ObjectPropertyKind, PropertyKey, Statement, VariableDeclaration, VariableDeclarator,
};
pub(crate) use oxc_parser::Parser;
pub(crate) use oxc_span::{GetSpan, SourceType};
pub(crate) use relation_index::RelationIndex;
pub(crate) use std::path::{Path, PathBuf};

// New modules: declare a helper as a child of the module that uses it
// (`mod spy;` in `mock_payload_guard.rs`, file `mock_payload_guard/spy.rs`)
// and a module's unit tests as its own `#[cfg(test)] mod tests;`. Insertions
// here from independent PRs keep landing in the same alphabetical gap and the
// merge queue ejects one of them (#19099). Add a line here only for a module
// several siblings import through this file.
mod actionability;
#[cfg(test)]
mod actionability_proptest_tests;
mod added_alternative_guard;
#[cfg(test)]
mod added_alternative_guard_tests;
mod added_guard_witness;
mod admission;
#[cfg(test)]
mod admission_tests;
mod angular_test_bed;
mod annotation_only;
#[cfg(test)]
mod annotation_only_tests;
mod argument_boundary;
mod arrow_fields;
mod assert_strict_equality;
#[cfg(test)]
mod assert_strict_equality_tests;
#[cfg(test)]
mod assertion_library_tests;
mod assertion_selection;
#[cfg(test)]
mod assertion_selection_tests;
mod assigned_field_return;
mod boundary_arm_guard;
mod boundary_input;
#[cfg(test)]
mod boundary_input_one_line_tests;
#[cfg(test)]
mod boundary_input_tests;
#[cfg(test)]
mod boundary_label_tests;
mod boundary_selection;
#[cfg(test)]
mod boundary_wrapped_parameter_write_tests;
mod bounded_read;
mod build_output;
mod bun_bridge;
mod call_argument_field;
mod call_lexer;
mod call_removal_guard;
#[cfg(test)]
mod call_removal_tests;
mod callback_argument;
mod callback_written_local;
mod caller_reach;
#[cfg(test)]
mod capability_disposition_tests;
mod catch_arm_guard;
mod changed_line_mocks;
mod changed_return;
mod class_entries;
mod class_field_values;
mod class_helpers;
mod class_heritage;
mod classifier;
mod clause_witness;
#[cfg(test)]
mod clause_witness_tests;
mod collapsed_observation_guard;
mod collapsed_ternary_guard;
mod committed_snapshot;
#[cfg(test)]
mod wide_space_tests;
pub(crate) use committed_snapshot::is_repository_boundary as snapshot_repository_boundary;
/// Test seam for the committed-source tests: the strength of each assertion
/// in `source` after committed-snapshot promotion under the current overlay.
#[cfg(test)]
pub(crate) fn committed_snapshot_strengths(
    root: &std::path::Path,
    relative: &std::path::Path,
    source: &str,
) -> Vec<crate::domain::OracleStrength> {
    let mut tests = extract_tests(relative, source);
    promote_committed_snapshots(root, relative, source, &mut tests);
    tests
        .iter()
        .flat_map(|test| &test.assertions)
        .map(|assertion| assertion.oracle_strength.clone())
        .collect()
}
mod commonjs_default_class;
mod commonjs_entries;
mod commonjs_reexports;
mod comparison_edit_guard;
mod computed_module_loads;
mod constant_key_guard;
mod constructor_message;
mod credited_constant;
mod custom_matcher_guard;
mod declaration_bindings;
mod decorated_entries;
mod deleted_lines;
#[cfg(test)]
mod deleted_lines_tests;
mod destructured_result;
mod direct_comparison;
mod discovery;
mod dropped_operand_guard;
mod dropped_term_guard;
mod dropped_term_reach;
mod effect_on_argument;
mod effect_owner_result;
mod effect_target;
mod enclosing_member;
mod enum_member_guard;
mod environment_gate;
mod equal_partial_expected;
mod error_payload_guard;
mod exact_actual_guard;
mod export_equals;
mod export_value_alias;
mod extraction_cache;
mod fact_prefetch;
mod fact_store;
mod fast_check;
#[cfg(test)]
mod fast_check_tests;
mod handed_object_writes;
mod named_object_calls;
mod object_methods;
mod one_value_check;
mod owner_load_paths;
mod parameter_stored_field_witness;
mod passed_closure_guard;
mod pending_promise_guard;
mod push_argument_guard;
mod react_hook_edit;
mod returned_array_effect;
mod returned_member_effect;
#[cfg(test)]
mod signed_literal_boundary_input_tests;
mod skipped_calls;
mod spy_test_file_names;
mod strictness_edit;
mod strictness_pair;
mod tap;
mod then_handler_rejected;
mod unseen_write;
pub(crate) use fact_store::TypeScriptFileFactStore;

mod parameter_field;

mod bodiless_signatures;
mod comment_whitespace_only;
mod erased_type_lines;
#[cfg(test)]
mod erased_type_lines_tests;
mod throw_reach;
mod uvu_suites;
type MultilineRanges = (Vec<(usize, usize)>, Vec<(usize, usize)>);
mod asserted_binding_guard;
mod collection_member_hint;
#[cfg(test)]
mod comment_whitespace_only_tests;
mod exported_class_members;
mod extend_plugin_reach;
#[cfg(test)]
mod fact_prefetch_tests;
#[cfg(test)]
mod fact_store_tests;
mod field_update_guard;
mod fixture_receivers;
mod focused_registration;
#[cfg(test)]
mod free_function_whole_call_tests;
mod function_replacement;
mod gap_reach;
mod generator_yield_forward;
mod getter_query_guard;
mod guard_decided_guard;
#[cfg(test)]
mod guard_decided_guard_tests;
mod guard_entry_guard;
mod helper_construction;
mod helper_inline;
#[cfg(test)]
mod helper_inline_tests;
mod hook_import;
mod hook_owner_guard;
mod hook_require;
#[cfg(test)]
mod identifier_write_scale_tests;
mod ignored_emit;
mod imported_recorders;
mod infection_shape;
#[cfg(test)]
mod infection_shape_tests;
mod inline_new_receiver;
mod inline_require;
#[cfg(test)]
mod inline_require_tests;
mod instance_assign_guard;
mod instance_class_guard;
mod instance_factories;
mod join_separator;
mod jsx_render;
#[cfg(test)]
mod line_index_tests;
mod literal_arm_return_guard;
mod literal_eval;
mod literal_mask;
mod literal_matcher_guard;
mod loaded_module_prototype_writes;
mod local_boundary_operand;
mod local_constant;
#[cfg(test)]
mod local_constant_tests;
mod local_initializer;
mod lookup_table_guard;
mod loop_bound_guard;
mod loop_exit_guard;
mod loose_literal_guard;
mod match_object_guard;
#[cfg(test)]
mod method_receiver_witness_tests;
mod method_replacement_guard;
mod mock_payload_guard;
mod mock_scope;
mod module_class_nodes;
mod module_constant_witness;
mod module_entries;
mod module_load_reach;
mod module_objects;
mod module_value_reads;
mod namespace_functions;
#[cfg(test)]
mod negated_jest_assertion_tests;
mod nest_testing_module;
mod nested_owner_call;
#[cfg(test)]
mod new_declaration_tests;
mod node_test_selection;
mod nullish_chain_guard;
mod object_member_replacement;
mod object_rows;
mod offpath_mocks;
mod old_owner;
mod omitted_default_flow;
#[cfg(test)]
#[path = "tests/omitted_default_flow_tests.rs"]
mod omitted_default_flow_tests;
mod one_line_guard_throw;
#[cfg(test)]
mod one_line_method_shape_tests;
#[cfg(test)]
mod owners_import_sharing_tests;
mod prototype_write_guard;
mod rtl_screen_query;
pub(crate) use nested_owner_call::{NestedOwnerIdentity, nested_owner_call};
mod oracle;
mod overwritten_methods;
mod owner_export_line;
#[cfg(test)]
mod owner_path_tests;
mod owners;
mod package;
#[cfg(test)]
mod predicate_activation_tests;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "policy:6435-projection-slice: command and LSP consumers follow in #6367"
    )
)]
mod project_facts;
mod prototype_methods;
#[cfg(test)]
mod prototype_methods_tests;
#[cfg(test)]
mod reexport_boundary_witness_tests;
mod value_hiding_guard;
mod vitest_config_selection;
mod workspace_test_loads;
pub(crate) use package::detect_framework_for_root;
#[cfg(test)]
mod ambient_declaration_tests;
#[cfg(test)]
mod assertion_form_tests;
#[cfg(test)]
mod asymmetric_matcher_tests;
#[cfg(test)]
mod conditional_assertion_tests;
mod loop_count_credit;
mod loop_count_guard;
mod loop_rows;
mod loop_scale_guard;
mod module_siblings;
mod nested_callback;
mod parse;
mod paths;
mod plain_blanks;
mod probe_shape;
mod pure_reads;
mod rebound_export_names;
mod reindented_lines;
#[cfg(test)]
mod rejection_equality_tests;
mod related_tests;
mod relation_index;
mod render_hook_result;
mod repair_export_writes;
#[cfg(test)]
mod replaced_block_tests;
mod replacement_flow;
mod repo;
#[cfg(test)]
mod repo_tests;
mod response_body_guard;
mod returned_clause_guard;
mod returned_closure_count;
mod returned_literal_pin_guard;
mod returned_method_guard;
mod returned_option_guard;
mod returned_state_guard;
mod rewritten_owner;
mod rounding_mode_guard;
mod row_discriminator;
#[cfg(test)]
mod row_discriminator_tests;
mod row_evidence;
mod row_miss;
#[cfg(test)]
mod row_miss_tests;
mod runner_alias_stubs;
mod runner_test_exclude;
mod runner_test_include;
mod runtime_skip;
#[cfg(test)]
mod self_comparing_assertion_tests;
mod setup_file_mocks;
mod shadow_index;
mod spread_override_guard;
mod static_class_receivers;
mod static_limit;
mod static_method_imports;
mod static_require_binding;
mod string_argument;
mod switch_return_witness;
mod symbol_key_clone_guard;
#[cfg(test)]
mod symbol_key_clone_guard_tests;
mod table_forms;
mod table_loop_rows;
mod table_row_guards;
mod table_rows;
mod ternary_arm_guard;
#[cfg(test)]
mod tests;
mod type_check_files;
mod type_only_lines;
mod typeof_kind;
#[cfg(test)]
mod typeof_kind_tests;
mod unread_components;
mod unused_default_guard;
mod version_run;
mod wait_for;
mod whole_owner_value;
// Declared here, not in `tests.rs`, so #7813/#7815 do not collide with #8476.
mod assertion_helper;
mod boolean_pin_guard;
mod boolean_projection_guard;
#[cfg(test)]
mod boolean_projection_guard_tests;
mod caught_throws;
mod close_to_guard;
mod default_parameter_witness;
mod implementation_tables;
mod inert_new_lines;
#[cfg(test)]
mod issue16244_masker_tests;
#[cfg(test)]
#[path = "tests/issue7483_masker_tests.rs"]
mod issue7483_masker_tests;
#[cfg(test)]
#[path = "tests/issue7813_alias_member_tests.rs"]
mod issue7813_alias_member_tests;
#[cfg(test)]
#[path = "tests/issue7815_typeof_mixed_tests.rs"]
mod issue7815_typeof_mixed_tests;
mod jest_config_selection;
mod private_rename;
mod registration_tables;
mod result_reach;
mod rethrow_wrapper;
mod returned_value_witness;
#[cfg(test)]
#[path = "tests/snapshot_subject_binding_tests.rs"]
mod snapshot_subject_binding_tests;
mod suite_factory;
mod suite_value;
#[cfg(test)]
mod suite_value_tests;
mod tests_extract;
#[cfg(test)]
mod tests_extract_chained_if_perf_tests;
#[cfg(test)]
mod tests_extract_tests;
mod throw_boundary_guard;
#[cfg(test)]
mod throw_boundary_tests;
pub(crate) mod tsconfig;
mod typed_loose_equality_guard;
mod types;
mod vitest_context;
mod workspace_packages;
mod wrapped_identifier_write;
mod zone_callbacks;

mod vitest_reexport;

// Re-export all submodule items unconditionally so that every sibling
// submodule's `use super::*;` resolves, and so that `tests.rs` which
// uses `use super::*;` can access all items.
pub(crate) use actionability::*;
pub(crate) use added_alternative_guard::*;
pub(crate) use admission::{
    RegistrationNames, TypeScriptAdmissionContext, TypeScriptAssertionAdmission,
};
pub(crate) use annotation_only::*;
pub(crate) use assert_strict_equality::strict_equality_truthiness_assertion;
pub(crate) use asserted_binding_guard::asserted_binding_demotions;
pub(crate) use assertion_selection::{
    TypeScriptAssertionSelection, row_projection_move, select_family_relevant_assertion,
};
pub(crate) use boolean_pin_guard::*;
pub(crate) use boolean_projection_guard::*;
pub(crate) use boundary_arm_guard::*;
pub(crate) use boundary_input::*;
pub(crate) use boundary_selection::{
    typescript_changed_boundary_is_equality_negation, typescript_changed_boundary_text,
    typescript_changed_line_is_first_body_statement,
};
pub(crate) use bounded_read::*;
pub(crate) use bun_bridge::*;
pub(crate) use call_lexer::inside_block_comment;
pub(crate) use class_entries::*;
pub(crate) use classifier::*;
pub(crate) use close_to_guard::*;
pub(crate) use collapsed_ternary_guard::*;
pub(crate) use collection_member_hint::*;
pub(crate) use committed_snapshot::*;
pub(crate) use comparison_edit_guard::*;
pub(crate) use custom_matcher_guard::*;
pub(crate) use decorated_entries::*;
pub(crate) use discovery::*;

/// Whether a reading asks if a file of this name exists: a component file, a
/// runner's configuration or a tool's.
pub(crate) fn presence_input(name: &str) -> bool {
    is_component_source_path(name)
        || vitest_config_selection::is_runner_config_name(name)
        || gap_reach::is_tool_config(name)
}
pub(crate) use dropped_operand_guard::*;
pub(crate) use dropped_term_guard::*;
pub(crate) use dropped_term_reach::*;
pub(crate) use equal_partial_expected::*;
pub(crate) use error_payload_guard::*;
pub(crate) use field_update_guard::*;
pub(crate) use instance_class_guard::*;
pub(crate) use instance_factories::*;
pub(crate) use literal_arm_return_guard::*;
pub(crate) use literal_matcher_guard::*;
pub(crate) use lookup_table_guard::*;
pub(crate) use loop_bound_guard::*;
pub(crate) use loop_exit_guard::*;
pub(crate) use loose_literal_guard::*;
pub(crate) use match_object_guard::*;
pub(crate) use mock_payload_guard::*;
pub(crate) use module_entries::*;
pub(crate) use nullish_chain_guard::*;
pub(crate) use object_rows::*;
pub(crate) use old_owner::OldOwner;
pub(crate) use oracle::*;
pub(crate) use owners::*;
pub(crate) use package::*;
pub(crate) use parse::*;
pub(crate) use paths::*;
pub(crate) use probe_shape::*;
pub(crate) use related_tests::*;
pub(crate) use returned_literal_pin_guard::*;
pub(crate) use returned_state_guard::*;
pub(crate) use returned_value_witness::*;
pub(crate) use rounding_mode_guard::*;
pub(crate) use row_miss::*;
pub(crate) use spread_override_guard::*;
pub(crate) use static_limit::*;
use suite_factory::SuiteFactoryExpansion;
pub(crate) use symbol_key_clone_guard::*;

/// Whether byte `at` belongs to a letter of a JavaScript name, `_` or `$`.
/// A blank outside ASCII, such as a non-breaking space, does not.
pub(crate) fn is_js_name_byte_at(bytes: &[u8], at: usize) -> bool {
    crate::analysis::is_name_byte_at(bytes, at) || bytes.get(at) == Some(&b'$')
}

/// One file's facts waiting for the end-of-phase-1 flush to the fact store.
struct PendingFactStore {
    key: fact_store::TypeScriptFileFactKey,
    facts: std::rc::Rc<extraction_cache::FileFacts>,
    test_extraction: Option<extraction_cache::TestExtraction>,
    /// `None` unless the partial-extraction check completed this run.
    partial_extraction: Option<PersistedPartialExtraction>,
}

impl PendingFactStore {
    /// A file with no test extraction (production file or parse error).
    fn facts_only(
        key: fact_store::TypeScriptFileFactKey,
        facts: &std::rc::Rc<extraction_cache::FileFacts>,
    ) -> Self {
        Self {
            key,
            facts: std::rc::Rc::clone(facts),
            test_extraction: None,
            partial_extraction: None,
        }
    }
}
pub(crate) use collapsed_observation_guard::{
    TypeScriptChangedReturnLiteral, ts_changed_return_field, ts_changed_return_literal,
};
pub(crate) use table_loop_rows::*;
pub(crate) use table_rows::*;
pub(crate) use ternary_arm_guard::*;
pub(crate) use tests_extract::*;
pub(crate) use throw_boundary_guard::*;
#[cfg(test)]
pub(crate) use tsconfig::load_alias_map;
pub(crate) use tsconfig::{
    TsAliasMap, TsAliasMapLoadGap, TsAliasUnresolveCause, load_alias_map_with_read_error,
};
pub(crate) use typed_loose_equality_guard::*;
pub(crate) use types::*;
pub(crate) use value_hiding_guard::*;

/// TypeScript / JavaScript preview adapter.
///
/// Stateless: routing, parsing, and per-file extraction only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TypeScriptAdapter;

pub(crate) fn source_type_for(path: &Path) -> SourceType {
    let source_type = source_type_for_extension(path);
    // `*.d.ts` / `*.d.mts` / `*.d.cts` are declaration files: every top-level
    // declaration is ambient, so `export const x: T;` is valid there and a
    // parse error only when read as ordinary TypeScript (#10812).
    let declaration_file = matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("ts" | "mts" | "cts")
    ) && path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.ends_with(".d"));
    source_type.with_typescript_definition(declaration_file)
}

fn source_type_for_extension(path: &Path) -> SourceType {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("tsx") => SourceType::tsx(),
        Some("ts") => SourceType::ts(),
        Some("jsx") => SourceType::jsx(),
        // oxc 0.130 exposes no `mts()`/`cts()` constructors, so build the
        // TypeScript ESM/CJS flavors from `ts()` plus the module-kind
        // markers, mirroring how `js` maps onto `mjs()` below.
        Some("mts") => SourceType::ts().with_module(true),
        Some("cts") => SourceType::ts().with_commonjs(true),
        Some("mjs") => SourceType::mjs(),
        Some("cjs") => SourceType::cjs(),
        Some("js") => SourceType::mjs(),
        _ => SourceType::mjs(),
    }
}

/// Owners whose cross-module callers were not followed because more than
/// `MAX_CROSS_MODULE_ENTRIES` of them call it, keyed by owner identity (#13592).
type FanInLimitedOwners = std::collections::HashSet<(PathBuf, String, usize)>;

/// Per-run reach facts a changed owner's line context reads: the fan-in
/// limit (#13592), the modules a computed load may reach (#18359) and the
/// modules below a component file ripr does not read (#20700).
#[derive(Clone, Copy)]
struct OwnerReachLimits<'r> {
    unread_components: &'r unread_components::UnreadComponents<'r>,
    fan_in_limited: &'r FanInLimitedOwners,
    computed_load_reach: &'r computed_module_loads::ComputedLoadReach,
    caller_reach: &'r caller_reach::CallerReachIndex<'r>,
    untied_build_loads: &'r build_output::UntiedBuildLoads,
    math_patched_elsewhere: bool,
    /// The workspace's test files that may skip a test, read to name a call
    /// that sits only in a skipped one (#20706).
    skipping_tests: &'r skipped_calls::SkippingTests<'r>,
}

/// The per-owner line context every changed-line pass (added and deleted)
/// shares, carrying the owner's fan-in limit so no pass can drop it (#13592).
fn changed_owner_line_context<'a>(
    owner: &TypeScriptOwner,
    all_tests: &'a [TypeScriptTest],
    workspace_root: &Path,
    reexport_index: &related_tests::ReExportIndex,
    relation_index: &relation_index::RelationIndex,
    reach_limits: OwnerReachLimits<'_>,
    module_graph: &offpath_mocks::ModuleGraphInputs<'_>,
) -> OwnerLineContext<'a> {
    let OwnerReachLimits {
        unread_components,
        fan_in_limited,
        computed_load_reach,
        caller_reach,
        untied_build_loads,
        math_patched_elsewhere,
        skipping_tests,
    } = reach_limits;
    let mut context = owner_line_context(
        owner,
        all_tests,
        Some(workspace_root),
        reexport_index,
        relation_index,
        module_graph.alias_map,
    );
    context.math_patched_elsewhere = math_patched_elsewhere;
    context.cross_module_fan_in_limited =
        fan_in_limited.contains(&(owner.file.clone(), owner.name.clone(), owner.start_line));
    // The classifier reads it only when no test relates the owner: the
    // disclosure replaces a `no_static_path` and nothing else.
    if !computed_load_reach.is_empty() {
        context.untraced_reach = computed_load_reach
            .importer_of(
                owner,
                reexport_index,
                module_graph.alias_map,
                Some(workspace_root),
            )
            .map(|(load, module)| {
                classifier::UntracedReach::ComputedLoad(classifier::computed_module_load_missing(
                    owner,
                    &load.test_file,
                    load.line,
                    module,
                ))
            });
    }
    if context.untraced_reach.is_none() && context.related_candidates.is_empty() {
        context.untraced_reach = unread_components.reach(owner, reexport_index).map(|reach| {
            classifier::UntracedReach::Component {
                own_test: reach.own_test,
                missing: reach.missing,
            }
        });
    }
    // #21293: read only for an owner that would say "no test found".
    if context.related_candidates.is_empty() {
        context.caller_reach = caller_reach.caller_reach_of(owner);
    }
    context.untied_build_output =
        untied_build_loads.disclosure(workspace_root, &owner.file, &owner.name);
    if context.related_candidates.is_empty() {
        context.skipped_call = skipped_calls::skipped_call_of(
            owner,
            skipping_tests,
            reexport_index,
            module_graph.alias_map,
            Some(workspace_root),
        );
    }
    // #17574: a mock of a module off the owner's path does not limit it.
    context.mock_paths = offpath_mocks::retain_owner_path_mocks(
        owner,
        &context.related_candidates,
        &context.mock_paths,
        module_graph,
    );
    context.unrecognized_runner = unrecognized_runner_for_owner(&owner.file, workspace_root);
    // #18083: a runner setup mock limits only an owner that uses its module.
    offpath_mocks::add_inherited_owner_mocks(
        &mut context.mock_paths,
        owner,
        &context.related_candidates,
        module_graph,
    );
    if !context.mock_paths.is_empty() {
        context.mock_carriers = offpath_mocks::mock_carriers(
            owner,
            &context.related_candidates,
            &context.mock_paths,
            module_graph,
        );
    }
    context
}

/// What the Vue ref reader needs beyond the owner's current source (#21299).
/// `None` for a file whose diff touches no `.value`.
fn ref_write_facts<'a>(
    owner: &TypeScriptOwner,
    all_tests: &'a [TypeScriptTest],
    context: &OwnerLineContext<'a>,
    source: Option<&str>,
    changed: &crate::analysis::diff::ChangedFile,
    module_graph: &'a offpath_mocks::ModuleGraphInputs<'a>,
) -> Option<classifier::RefWriteFacts<'a>> {
    changed
        .added_lines
        .iter()
        .chain(&changed.removed_lines)
        .any(|line| line.text.contains(".value"))
        .then_some(())?;
    let read_files: std::collections::HashSet<&'a Path> = context
        .related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .map(|candidate| candidate.test.file.as_path())
        .collect();
    let owner_module = normalized_module_path(&owner.file);
    // A test loads a method with its class or object.
    let (owner_name, is_method) = match owner.owner_kind {
        OwnerKind::ClassMethod => (owner.class_name.clone()?, true),
        _ => (owner.name.clone(), false),
    };
    let answer = std::cell::OnceCell::new();
    Some(classifier::RefWriteFacts {
        old_source: comment_whitespace_only::reconstruct_old_source(
            source?,
            &changed.added_lines,
            &changed.removed_lines,
        ),
        removed_lines: changed.removed_lines.clone(),
        // The import walk reads every test file, so it waits until the rule
        // would otherwise withdraw the credit.
        loaded_by_other_tests: std::rc::Rc::new(move || {
            *answer.get_or_init(|| {
                offpath_mocks::module_loaded_by_other_tests(
                    (&owner_module, &owner_name),
                    is_method,
                    all_tests,
                    &read_files,
                    module_graph,
                )
            })
        }),
    })
}

/// First owner in source order whose span contains `line`, over a
/// start-line-sorted slice and its prefix-max of end lines (#10021).
/// `file_owners` must be sorted by `start_line` (stable, so equal start
/// lines keep extraction order); `end_prefix_max[i]` is the maximum
/// `end_line` over `file_owners[..=i]`. Two binary searches keep the
/// per-changed-line lookup at O(log n) instead of the old O(n) scan of the
/// workspace owner vec per line.
fn owner_index_for_line(
    file_owners: &[TypeScriptOwner],
    end_prefix_max: &[usize],
    line: usize,
) -> Option<usize> {
    debug_assert_eq!(file_owners.len(), end_prefix_max.len());
    // Owners starting after `line` cannot contain it.
    let hi = file_owners.partition_point(|owner| owner.start_line <= line);
    // The first index whose prefix-max reaches `line` is the first owner in
    // source order that can still be live at `line`; every earlier owner
    // ended before it. Within the start-line-sorted prefix that owner
    // contains `line` exactly when its own end line reaches it.
    let idx = end_prefix_max[..hi].partition_point(|max_end| *max_end < line);
    (idx < hi && line <= file_owners[idx].end_line).then_some(idx)
}

/// Per-file owner resolution for the changed-line classifier (#10021), with
/// the extraction-faithfulness guard from the #10024 review.
///
/// The binary-search index is only faithful to the old extraction-order scan
/// while the file's owners are already non-decreasing in start line. A
/// normalized-path collision (e.g. `src/a/b.ts` and a literal `src/a\b.ts`,
/// which `normalized_path` spells identically on every platform) or an
/// extraction quirk can invert two overlapping owners; a start-line sort
/// would then change which owner a changed line resolves to, changing the
/// finding ID and its classification. A non-monotonic group keeps extraction
/// order and the old linear scan — rare, and byte-identical to pre-index
/// behavior.
enum FileOwnerPlan {
    /// Start-monotonic group: stable-sorted (a no-op on a monotonic group, so
    /// extraction order survives) plus the prefix-max of end lines.
    Indexed {
        owners: Vec<TypeScriptOwner>,
        end_prefix_max: Vec<usize>,
    },
    /// Non-monotonic group: extraction-order linear scan per changed line.
    Linear(Vec<TypeScriptOwner>),
}

impl FileOwnerPlan {
    fn build(file_owners: Vec<TypeScriptOwner>) -> Self {
        let start_monotonic = file_owners
            .iter()
            .zip(file_owners.iter().skip(1))
            .all(|(earlier, later)| earlier.start_line <= later.start_line);
        if start_monotonic {
            let mut owners = file_owners;
            owners.sort_by_key(|owner| owner.start_line);
            let mut end_prefix_max: Vec<usize> = Vec::with_capacity(owners.len());
            let mut max_end_line = 0usize;
            for owner in &owners {
                max_end_line = max_end_line.max(owner.end_line);
                end_prefix_max.push(max_end_line);
            }
            Self::Indexed {
                owners,
                end_prefix_max,
            }
        } else {
            Self::Linear(file_owners)
        }
    }

    fn owners(&self) -> &[TypeScriptOwner] {
        match self {
            Self::Indexed { owners, .. } => owners,
            Self::Linear(owners) => owners,
        }
    }

    /// First owner whose span contains `line`, exactly as the pre-index
    /// extraction-order scan selected it: the binary-search index for a
    /// monotonic group, a linear scan over extraction order otherwise.
    /// Test-only shorthand: production callers that resolve an owner also
    /// need its plan index for the context memo, so they use
    /// `owner_index_and_ref_for_line` directly.
    #[cfg(test)]
    fn owner_for_line(&self, line: usize) -> Option<&TypeScriptOwner> {
        self.owner_index_and_ref_for_line(line)
            .map(|(_, owner)| owner)
    }

    /// Owner resolution plus the owner's index within this plan. The index
    /// is unique per owner, so the changed-line classifier can memoize
    /// per-owner line context by `usize` instead of cloning the owner's
    /// file and name Strings for every HashMap key.
    fn owner_index_and_ref_for_line(&self, line: usize) -> Option<(usize, &TypeScriptOwner)> {
        match self {
            Self::Indexed {
                owners,
                end_prefix_max,
            } => {
                let idx = owner_index_for_line(owners, end_prefix_max, line)?;
                owners.get(idx).map(|owner| (idx, owner))
            }
            Self::Linear(owners) => owners
                .iter()
                .position(|owner| owner.start_line <= line && line <= owner.end_line)
                .and_then(|idx| owners.get(idx).map(|owner| (idx, owner))),
        }
    }

    /// Index of the owner identified by `(name, start_line, end_line)`
    /// within this plan, for callers that resolved the owner outside the
    /// plan (the removed-lines pass scans the extraction-order workspace
    /// vec). The plan holds the same filtered owner set, so the identity
    /// resolves for exactly the owners that pass resolved. O(log n) plus
    /// the equal-start group on the sorted variant; the `Linear` variant
    /// stays an extraction-order scan. As with the old
    /// `(file, name, start, end)` memo key, two owners sharing the whole
    /// identity collapse to one memoized context — the same over-share the
    /// tuple key produced.
    fn owner_index_by_span(&self, name: &str, start_line: usize, end_line: usize) -> Option<usize> {
        match self {
            Self::Indexed { owners, .. } => {
                let first = owners.partition_point(|owner| owner.start_line < start_line);
                owners[first..]
                    .iter()
                    .take_while(|owner| owner.start_line == start_line)
                    .position(|owner| owner.name == name && owner.end_line == end_line)
                    .map(|offset| first + offset)
            }
            Self::Linear(owners) => owners.iter().position(|owner| {
                owner.name == name && owner.start_line == start_line && owner.end_line == end_line
            }),
        }
    }
}

impl LanguageAdapter for TypeScriptAdapter {
    fn accepts_path(&self, path: &Path) -> bool {
        matches!(route(path), Some(LanguageId::TypeScript))
    }

    fn analyze_diff(
        &self,
        options: &AnalysisOptions,
        _oracle_policy: &OraclePolicy,
        changed_files: &[ChangedFile],
    ) -> Result<LanguageDiffResult, String> {
        Self::analyze_diff_with_read_limits(
            options,
            changed_files,
            ts_file_read_limit(),
            ts_workspace_read_budget(),
        )
    }

    fn analyze_repo(
        &self,
        options: &AnalysisOptions,
        _oracle_policy: &OraclePolicy,
    ) -> Result<LanguageRepoResult, String> {
        // Bounded native repo-mode producer (#5545): see `repo.rs`. A capped,
        // unreadable or partially indexed run discloses itself through
        // `partial_reason` on the shared `language_runs` channel.
        repo::analyze_repo(options, &crate::config::TypescriptLanguageConfig::default())
    }
}

impl TypeScriptAdapter {
    /// [`LanguageAdapter::analyze_repo`] plus the `[languages.typescript]
    /// handwritten_files` declarations (#7386), so repo mode admits the same
    /// declared hand-written sources diff mode does.
    pub(crate) fn analyze_repo_with_handwritten_env(
        options: &AnalysisOptions,
        typescript_config: &crate::config::TypescriptLanguageConfig,
    ) -> Result<LanguageRepoResult, String> {
        repo::analyze_repo(options, typescript_config)
    }

    /// The deterministic diff-mode core of [`LanguageAdapter::analyze_diff`]
    /// with the read caps injected (mirrors
    /// `PythonAdapter::analyze_diff_with_limits`: the trait method resolves
    /// the environment, this entry point carries the bounds, so tests can
    /// inject tiny caps without `set_var`, which edition 2024 forbids).
    pub(in crate::analysis::language::typescript) fn analyze_diff_with_read_limits(
        options: &AnalysisOptions,
        changed_files: &[ChangedFile],
        file_read_limit: u64,
        workspace_read_budget: u64,
    ) -> Result<LanguageDiffResult, String> {
        Self::analyze_diff_with_read_limits_and_handwritten(
            options,
            changed_files,
            file_read_limit,
            workspace_read_budget,
            &crate::config::TypescriptLanguageConfig::default(),
        )
    }

    /// [`analyze_diff_with_read_limits_and_handwritten`] with the
    /// environment-resolved read caps, for callers outside the TypeScript
    /// module (the pipeline).
    pub(crate) fn analyze_diff_with_handwritten_env(
        options: &AnalysisOptions,
        changed_files: &[ChangedFile],
        typescript_config: &crate::config::TypescriptLanguageConfig,
    ) -> Result<LanguageDiffResult, String> {
        Self::analyze_diff_with_read_limits_and_handwritten(
            options,
            changed_files,
            ts_file_read_limit(),
            ts_workspace_read_budget(),
            typescript_config,
        )
    }

    /// [`analyze_diff_with_read_limits`] plus the `[languages.typescript]
    /// handwritten_files` and `excluded_file_patterns` declarations (#7386,
    /// #5380): exact repository-relative paths admitted past the built-in
    /// excluded-directory conventions, and configured globs omitted from the
    /// walk and changed-file admission.
    pub(in crate::analysis::language::typescript) fn analyze_diff_with_read_limits_and_handwritten(
        options: &AnalysisOptions,
        changed_files: &[ChangedFile],
        file_read_limit: u64,
        workspace_read_budget: u64,
        typescript_config: &crate::config::TypescriptLanguageConfig,
    ) -> Result<LanguageDiffResult, String> {
        let handwritten = &typescript_config.handwritten_files;
        let excluded_file_patterns = &typescript_config.excluded_file_patterns;
        // Directory-module resolution (#4546) and the tsconfig outDir
        // mapping (#4551) are memoized for this run only (#4638 and #4800
        // reviews); the scope drops the cache when the run returns.
        let _directory_modules = DirectoryModuleCacheScope::open();
        // A diff that changes nothing this adapter would analyze needs no
        // workspace index, and the workspace-wide limitations below describe
        // files the diff never consulted. Return the empty complete result
        // before the walk instead of parsing every file for no finding.
        if !diff_needs_typescript_workspace(changed_files, handwritten, excluded_file_patterns) {
            return Ok(LanguageDiffResult {
                value_origins: Default::default(),
                findings: Vec::new(),
                harness_projections: Vec::new(),
                changed_files: 0,
                candidate_line_count: 0,
                changed_files_by_language: Vec::new(),
                partial_scope: None,
                skipped_files: 0,
                limitations: Vec::new(),
                rust_diagnostic_origins: Default::default(),
                rust_consumed_sources: Default::default(),
                preview_fact_cache: Default::default(),
                owner_opt_outs: Vec::new(),
            });
        }
        // Phase 1: discover and index every accepted file in the workspace
        // so we can find related tests for any owner regardless of whether
        // the test file itself changed in this diff.
        let changed_sources: Vec<&Path> = changed_files
            .iter()
            .map(|changed| changed.path.as_path())
            .filter(|path| {
                TypeScriptAdapter.accepts_path(path)
                    && !typescript_adapter_excludes_path(path, handwritten, excluded_file_patterns)
            })
            .collect();
        let workspace_scan = visit_workspace_with_changed_paths(
            &options.root,
            ts_workspace_file_limit(),
            handwritten,
            excluded_file_patterns,
            &changed_sources,
        );
        let workspace_walk_complete = ts_workspace_walk_is_complete(
            workspace_scan.truncated,
            workspace_scan.skipped_links,
            workspace_scan.unlisted_entries,
        );
        let mut workspace_files = workspace_scan.files;
        if workspace_scan.truncated {
            // #11767: a cut-short walk may never reach a file the diff itself
            // names, which would leave that change with no owner and no
            // finding at all. The diff is the authority for what changed, so
            // every accepted changed source joins the partial set.
            for &path in &changed_sources {
                if !workspace_files.iter().any(|file| file == path) {
                    workspace_files.push(path.to_path_buf());
                }
            }
            workspace_files.sort();
        }
        let changed_paths = changed_files
            .iter()
            .map(|changed| normalized_path(&changed.path))
            .collect::<Vec<_>>();
        let mut all_owners: Vec<TypeScriptOwner> = Vec::new();
        let mut changed_object_methods: Vec<TypeScriptOwner> = Vec::new();
        let mut all_tests: Vec<TypeScriptTest> = Vec::new();
        let mut node_test_lines = std::collections::HashMap::new();
        let workspace_vitest = WorkspaceVitest::discover(&options.root);
        let mut vitest_lines = std::collections::HashMap::new();
        // #17529: the root of a pnpm workspace may run its members' tests.
        let pnpm_root_vitest = package::PnpmRootVitest::discover(&options.root);
        let mut runner_imports = std::collections::HashMap::new();
        // Test files whose source names `node:test` (#20823).
        let mut files_naming_node_test = std::collections::HashSet::new();
        // Test files that import `test` from `ubqtest` (#21703).
        let mut ubq_test_files = std::collections::HashSet::new();
        let mut parse_limits: Vec<TypeScriptParseLimit> = Vec::new();
        let mut unparsed_tests: Vec<super::unparsed_test_files::UnparsedTestFile> = Vec::new();
        let mut read_failures: Vec<TypeScriptReadFailure> = Vec::new();
        let mut extraction_gaps: Vec<TypeScriptTestExtractionGap> = Vec::new();
        // Assertions credited under a condition static analysis cannot
        // evaluate (#8714): the credit stands, the disclosure carries the
        // "may never execute" caveat.
        let mut conditional_credit_gaps: Vec<TypeScriptConditionalCreditGap> = Vec::new();
        // Tests registered under an unevaluated `if` (#10438): indexed for
        // reach, never credited; one gap per test file.
        let mut conditional_registration_gaps: Vec<TypeScriptConditionalCreditGap> = Vec::new();
        let mut node_test_selection = node_test_selection::NodeTestSelection::default();
        let mut vitest_config_selection = vitest_config_selection::VitestConfigSelection::default();
        let mut jest_config_selection = jest_config_selection::JestConfigSelection::default();
        // Owner shapes the extractor does not index, detected on CHANGED
        // production files only (#4104-A): their changed lines produce no
        // finding today, so the disclosure is the only honest signal.
        let mut owner_extraction_gaps: Vec<TypeScriptOwnerExtractionGap> = Vec::new();
        // Files that vanished from the index entirely (unreadable): the real
        // count is reported instead of a hardcoded 0 so downstream consumers
        // can tell an empty workspace from a silently incomplete one.
        let mut skipped_files = 0usize;
        // Capped reads: every workspace source is read ONCE into a shared
        // cache under a per-file cap and a per-run aggregate byte budget
        // (bounded_read.rs, mirroring the edit_cage contract). Files over
        // either bound become named limitations; plain IO failures feed the
        // read-failure disclosure lane (#4099) as skipped files.
        let workspace_read = read_diff_sources_capped(
            &options.root,
            &workspace_files,
            &changed_sources,
            file_read_limit,
            workspace_read_budget,
        );
        let source_cache = workspace_read.sources;
        let workspace_test_loads = workspace_test_loads::WorkspaceTestLoads::build(&source_cache);
        let consumed_sources = workspace_read.consumed;
        // The diff spells a line as its file does (#22792).
        let plain_changes =
            plain_blanks::changed_files_with_plain_blanks(changed_files, &source_cache);
        let changed_files = plain_changes.as_deref().unwrap_or(changed_files);
        // #17556: a file named like a test (`src/scripts/test.js`) that a
        // readable Jest config excludes is production code, so its edits are
        // probed.
        let runner_excluded = runner_test_exclude::jest_excluded_name_only_tests(
            &options.root,
            &workspace_files,
            &source_cache,
        );
        // #17394: files a runner config's include patterns name are tests too,
        // so the code they call is not read as having no test path.
        // The convention predicate here honours those Jest exclusions, so an
        // excluded production file cannot seed a re-run test (#17404).
        let runner_tests = runner_test_include::runner_included_test_files(
            &workspace_files,
            &source_cache,
            |path: &Path| {
                is_test_file(path)
                    && (runner_excluded.is_empty()
                        || !runner_excluded.contains(&normalized_path(path)))
            },
        );
        let is_test = |path: &Path| {
            (is_test_file(path)
                && (runner_excluded.is_empty()
                    || !runner_excluded.contains(&normalized_path(path))))
                || (!runner_tests.is_empty() && runner_tests.contains(&normalized_path(path)))
        };
        // Changed files skipped as tests only by name whose source shows no
        // test shape: when they hold every changed line, say so (#17556).
        let mut name_only_test_skips: Vec<PathBuf> = Vec::new();
        // Normalized-key view of the cache so Phase 2 can look a changed
        // file's source up regardless of path-separator spelling (the
        // `parse_limit_for_file` convention).
        let source_by_normalized: std::collections::HashMap<String, &String> = source_cache
            .iter()
            .map(|(key, source)| (normalized_path(key), source))
            .collect();
        let read_limits: Vec<TypeScriptParseLimit> = workspace_read
            .limits
            .into_iter()
            .map(|(file, err)| TypeScriptParseLimit {
                file,
                reason: err.reason(),
            })
            .collect();
        for (file, error) in workspace_read.io_failures {
            skipped_files += 1;
            read_failures.push(TypeScriptReadFailure { file, error });
        }
        // #18940: a member can be said to be spelled nowhere only when
        // the walk reached every source and every source was read. A file
        // the configuration excludes was not read.
        let workspace_read_complete = workspace_walk_complete
            && read_limits.is_empty()
            && read_failures.is_empty()
            && excluded_file_patterns.is_empty();
        // Build tsconfig.json alias map unless explicitly opted out (RIPR-SPEC-0099).
        // fail-closed: None when the flag is explicitly set false, when tsconfig is absent, when extends/
        // references are present, or when any other parse/resolution failure occurs.
        // A capped-read size limit on the config itself is surfaced below as a
        // named limitation rather than failing silently closed.
        let (alias_map, alias_read_limit, alias_load_gap): (Option<TsAliasMap>, _, _) =
            if options.resolve_tsconfig_paths {
                load_alias_map_with_read_error(&options.root)
            } else {
                // Flag explicitly false: no gap — the MapUnavailable cause carries the
                // honest "set the flag back to true" advice for this path (#4106-B).
                (None, None, None)
            };
        // In-workspace package names resolve whether or not the tsconfig
        // flag is on (#4554): `import ... from '@scope/pkg/sub'` in a sibling
        // package's test names that package's source when its manifest says
        // so unambiguously. The load gap is kept, so alias advice is as before.
        let workspace_packages =
            workspace_packages::WorkspacePackages::discover(&options.root, &workspace_files);
        let alias_map = if workspace_packages.is_empty() {
            alias_map
        } else {
            Some(match alias_map {
                Some(map) => map.with_workspace_packages(workspace_packages),
                None => TsAliasMap::workspace_packages_only(&options.root, workspace_packages),
            })
        };
        // Per-package `paths` configs (#12754): a nested `paths`-declaring
        // config is resolved for its own importers, so its content joins the
        // cache digest, and a map must exist even with no root config.
        let nested_configs = if options.resolve_tsconfig_paths {
            // The fingerprint only feeds the persisted-facts digest, so it
            // reads the configs through the root's identity: `.` and the
            // absolute spelling of one root must fingerprint alike (#17533).
            let root_identity =
                std::fs::canonicalize(&options.root).unwrap_or_else(|_| options.root.clone());
            tsconfig::nested_configs_fingerprint(&root_identity, &workspace_files)
        } else {
            None
        };
        let alias_map = match nested_configs {
            Some(fingerprint) => Some(
                alias_map
                    .unwrap_or_else(|| {
                        TsAliasMap::workspace_packages_only(
                            &options.root,
                            workspace_packages::WorkspacePackages::default(),
                        )
                    })
                    .with_nested_configs(fingerprint),
            ),
            None => alias_map,
        };
        let alias_map_ref: Option<&TsAliasMap> = alias_map.as_ref();

        // #10725: persistent per-file fact store. One content-keyed lookup
        // per workspace file; a hit rehydrates the process-lifetime caches
        // below (so the loop body is unchanged), a miss or a corrupt entry
        // recomputes and queues the facts for storing after the loop.
        // Counts are real admissions only — the `-v` line renders them.
        let fact_store = fact_store::TypeScriptFileFactStore::at(&options.root);
        let mut fact_cache_stats = PreviewFactCacheStats::zero_work();
        // An unusable base is reported once; nothing is read or stored.
        fact_cache_stats.unusable_base = fact_store.unusable_base_reason().map(str::to_owned);
        let fact_store_usable = fact_cache_stats.unusable_base.is_none();
        // `(key, approx bytes, facts, extraction)` for every file this run
        // recomputed. Deferred so storing never interleaves with parsing;
        // worker-refusal files never reach here, exactly like the memory
        // cache, and are not persisted.
        // Export facts of every cleanly parsed non-test file, kept for the
        // re-export index: the facts cache clears itself at its entry bound,
        // which a large workspace exceeds within this loop.
        let mut plain_require_locals = std::collections::HashMap::new();
        let mut export_facts_by_file: std::collections::HashMap<PathBuf, ModuleExportFacts> =
            std::collections::HashMap::new();
        let mut pending_fact_stores: Vec<PendingFactStore> = Vec::new();
        // #13832: derive upcoming files' facts on a few threads, one window
        // at a time; each result is seeded right before the loop's own
        // lookup below, so the loop body and its outputs are unchanged.
        let prefetch_workers = fact_prefetch::workers();
        let prefetch_window = fact_prefetch::window(prefetch_workers);
        let mut prefetched = fact_prefetch::Prefetched::default();

        for (file_index, relative) in workspace_files.iter().enumerate() {
            if prefetch_workers > 1 && file_index % prefetch_window == 0 {
                let upcoming = workspace_files
                    .iter()
                    .skip(file_index)
                    .take(prefetch_window)
                    .filter_map(|relative| {
                        let source = source_cache.get(relative)?;
                        if extraction_cache::file_facts_in_memory(
                            relative,
                            source,
                            &options.root,
                            alias_map_ref,
                        ) {
                            return None;
                        }
                        // The same lossless-path rule as the loop's lookup.
                        let path_is_lossless = relative
                            .to_str()
                            .is_some_and(|path| cfg!(windows) || !path.contains('\\'));
                        Some(fact_prefetch::PrefetchRequest {
                            relative,
                            source,
                            tests: is_test(relative)
                                && !extraction_cache::test_extraction_in_memory(relative, source),
                            store: (fact_store_usable && path_is_lossless).then_some(&fact_store),
                        })
                    })
                    .collect::<Vec<_>>();
                prefetched = fact_prefetch::derive_window(
                    &upcoming,
                    &options.root,
                    alias_map_ref,
                    prefetch_workers,
                );
            }
            let Some(source) = source_cache.get(relative) else {
                continue;
            };
            let (fact_key, stored) = match prefetched.take_stored(relative) {
                Some((key, persisted)) => (key, Some(persisted)),
                None => (
                    fact_store::TypeScriptFileFactKey::new(
                        relative,
                        source,
                        &options.root,
                        alias_map_ref,
                    ),
                    None,
                ),
            };
            let mut recomputed_facts = false;
            // The partial-extraction verdict a persisted envelope recorded for
            // this file (`None`: not recorded, so it is computed below).
            let mut persisted_gap: Option<Option<TypeScriptTestExtractionGap>> = None;
            // A process that already holds this file's facts (an LSP refresh)
            // neither reads nor rewrites the envelope.
            let in_memory = extraction_cache::file_facts_in_memory(
                relative,
                source,
                &options.root,
                alias_map_ref,
            ) && (!is_test(relative)
                || extraction_cache::test_extraction_in_memory(relative, source));
            // An envelope is named by the normalized path, but a test
            // extraction embeds the exact one; a Unix filename with a literal
            // backslash (or a non-UTF-8 name) would share an envelope with its
            // folded twin, so such a file is neither read nor persisted
            // (#10725 review). On Windows the backslash is the separator, so
            // folding it loses nothing.
            let path_is_lossless = relative
                .to_str()
                .is_some_and(|path| cfg!(windows) || !path.contains('\\'));
            let lookup = if fact_store_usable && path_is_lossless && !in_memory {
                Some(stored.map_or_else(
                    || fact_store.load(&fact_key),
                    crate::analysis::seam_cache::CacheLoad::Hit,
                ))
            } else {
                None
            };
            match lookup {
                None => {}
                Some(crate::analysis::seam_cache::CacheLoad::Hit(persisted)) => {
                    prefetched.discard(relative);
                    fact_cache_stats.hits += 1;
                    persisted_gap = persisted
                        .partial_extraction
                        .as_ref()
                        .and_then(|recorded| recorded.restore(relative));
                    extraction_cache::seed_file_facts(
                        relative,
                        source,
                        &options.root,
                        alias_map_ref,
                        std::rc::Rc::new(persisted.file_facts),
                    );
                    if let Some(test_extraction) = persisted.test_extraction {
                        extraction_cache::seed_test_extraction(
                            relative,
                            source,
                            std::rc::Rc::new(test_extraction),
                        );
                    }
                }
                Some(crate::analysis::seam_cache::CacheLoad::Miss) => {
                    fact_cache_stats.misses += 1;
                    recomputed_facts = true;
                    // A miss against a snapshot entry means the file's
                    // content changed under a persisted envelope — the
                    // content-invalidation signal (#2175: a stat tuple is
                    // never consulted).
                    if fact_store.knows_file(&normalized_path(relative)) {
                        fact_cache_stats.invalidated_files.insert(relative.clone());
                    }
                }
                Some(crate::analysis::seam_cache::CacheLoad::CorruptIgnored { .. }) => {
                    fact_cache_stats.corrupt_ignored += 1;
                    fact_cache_stats.misses += 1;
                    recomputed_facts = true;
                }
            }
            // #10071: ONE combined parse per file yields the parse status
            // plus owners, export facts, and phase-2 facts; the re-export
            // index and phase 2 then reuse the cached entry instead of
            // re-parsing. A refused/failed parse (`Err`) and a parse error
            // (`Some(parse_error)`) disclose exactly like the previous
            // dedicated parse-error pass.
            prefetched.seed_facts(relative, source, &options.root, alias_map_ref);
            let facts = match extraction_cache::file_facts_cached(
                relative,
                source,
                &options.root,
                alias_map_ref,
            ) {
                Ok(facts) => facts,
                Err(reason) => {
                    // Disclose parse failures for CHANGED files of either role:
                    // a changed production file's added lines are never
                    // classified, and a changed test file's tests silently
                    // vanish from `all_tests` (which can flip owners to false
                    // `no_static_path`). Unchanged-file parse errors stay out
                    // of the diff-scoped limitation set; the per-file index
                    // effect is bounded to owners this diff touches.
                    if changed_paths
                        .iter()
                        .any(|changed| changed == &normalized_path(relative))
                    {
                        parse_limits.push(TypeScriptParseLimit {
                            file: relative.clone(),
                            reason,
                        });
                    } else if is_test_file(relative) {
                        // #21360: disclosed below when it calls a finding's owner.
                        unparsed_tests.push(super::unparsed_test_files::UnparsedTestFile {
                            path: normalized_path(relative),
                            reason,
                            source_key: relative.clone(),
                        });
                    }
                    continue;
                }
            };
            if let Some(reason) = &facts.parse_error {
                // Same changed-file disclosure contract as the `Err` arm:
                // parse-error files are owned by the parse-limit lane.
                if changed_paths
                    .iter()
                    .any(|changed| changed == &normalized_path(relative))
                {
                    parse_limits.push(TypeScriptParseLimit {
                        file: relative.clone(),
                        reason: reason.clone(),
                    });
                } else if is_test_file(relative) {
                    unparsed_tests.push(super::unparsed_test_files::UnparsedTestFile {
                        path: normalized_path(relative),
                        reason: reason.clone(),
                        source_key: relative.clone(),
                    });
                }
                // Parse-error facts persist like clean ones: the envelope is
                // content-keyed, so the cached default facts are as honest as
                // the in-memory cache's.
                if recomputed_facts {
                    pending_fact_stores.push(PendingFactStore::facts_only(fact_key, &facts));
                }
                continue;
            }
            if is_test(relative) {
                // #10017: extraction is a pure function of (path, source) and
                // is served from the content-keyed cache; the clone below is
                // what snapshot promotion mutates, so promotion still reads
                // the filesystem on every run.
                prefetched.seed_tests(relative, source);
                let (extraction, extraction_failure) =
                    extraction_cache::test_extraction_cached_disclosing(relative, source);
                // #11132: a parse-worker failure during test extraction
                // serves an empty extraction. That must not read as "this
                // file registers no tests" (a false `no_static_path`), so it
                // is disclosed through the same typed partial-extraction
                // limitation as an unindexed registration shape.
                if let Some(reason) = extraction_failure {
                    extraction_gaps.push(TypeScriptTestExtractionGap {
                        file: relative.clone(),
                        sample_line: 1,
                        shape: "test extraction unavailable (parse worker failed)",
                        snippet: reason,
                    });
                }
                // A worker failure serves an empty extraction it never caches;
                // only a cached extraction is a function of the bytes.
                let persistable = recomputed_facts
                    && fact_store::export_facts_are_disk_independent(&facts)
                    && extraction_cache::test_extraction_in_memory(relative, source);
                let (mut tests, conditional_credit_gap, expansion) = (
                    extraction.0.clone(),
                    extraction.1.clone(),
                    extraction.2.clone(),
                );
                // RIPR-SPEC-0258: a committed snapshot entry pins the value.
                // The tests of a suite-factory call carry the factory's
                // snapshot call once per expansion, so the file's calls are
                // counted the same way.
                let counted = expansion
                    .as_ref()
                    .map(SuiteFactoryExpansion::snapshot_source);
                promote_committed_snapshots(
                    &options.root,
                    relative,
                    counted.as_deref().unwrap_or(source),
                    &mut tests,
                );
                // A recognized test file that parses but registers test
                // shapes the extractor drops (template-literal titles,
                // tagged-template `.each`, tests generated in loops or
                // callbacks) gets a partial-extraction disclosure so a
                // confident `no_static_path` is known to be possibly false.
                // The verdict is a pure function of the file's bytes (promotion
                // only rewrites assertions, never `body_text`), so a warm run
                // serves the recorded one instead of parsing the file again.
                // Only a completed check is recorded: a worker failure says
                // nothing about the file.
                let (partial, partial_checked) = match persisted_gap {
                    Some(recorded) => (recorded, false),
                    None => match try_detect_partial_test_extraction_expanded(
                        relative,
                        source,
                        &tests,
                        expansion.as_ref(),
                    ) {
                        Ok(gap) => (gap, true),
                        Err(_) => (None, false),
                    },
                };
                if persistable {
                    // Persist the raw cached extraction (pre-promotion), so a
                    // warm run re-applies snapshot promotion from disk facts
                    // exactly like a memory hit does.
                    pending_fact_stores.push(PendingFactStore {
                        key: fact_key,
                        facts: std::rc::Rc::clone(&facts),
                        test_extraction: Some((*extraction).clone()),
                        partial_extraction: partial_checked
                            .then(|| PersistedPartialExtraction::of(partial.as_ref())),
                    });
                }
                if let Some(gap) = partial {
                    extraction_gaps.push(gap);
                }
                // #8714: an extracted assertion sitting under an unevaluated
                // branch condition keeps its credit; the disclosure records
                // that the branch (and the oracle) may never execute. The gap
                // came out of the same parse as the extraction (one parse per
                // file, not two).
                if let Some(gap) = conditional_credit_gap {
                    conditional_credit_gaps.push(gap);
                }
                // #17986: tests of a file the package's `node --test` script
                // does not select do not run; they keep their reach and lose
                // their credit, like a conditionally registered test.
                let loads_node_test = tests.iter().any(|test| {
                    test.imports_in_file
                        .iter()
                        .any(|import| import.source == "node:test")
                });
                // #17986: the same for a Vitest or Jest file the project's
                // config leaves out.
                let loads_vitest = tests.iter().any(|test| {
                    test.imports_in_file
                        .iter()
                        .any(|import| import.source == "vitest")
                });
                let loads_jest = tests.iter().any(|test| {
                    test.imports_in_file
                        .iter()
                        .any(|import| import.source == "@jest/globals")
                });
                let unselected = if loads_node_test {
                    node_test_selection.unselected(&options.root, relative, &workspace_test_loads)
                } else if loads_vitest {
                    vitest_config_selection.unselected(
                        &options.root,
                        relative,
                        &source_cache,
                        true,
                        &workspace_test_loads,
                    )
                } else if loads_jest {
                    jest_config_selection.unselected(
                        &options.root,
                        relative,
                        &source_cache,
                        true,
                        &workspace_test_loads,
                    )
                } else if !tests.is_empty()
                    && tests.iter().all(|test| {
                        test.imports_in_file.iter().all(|import| {
                            !vitest_config_selection::names_runner_module(&import.source)
                        })
                    })
                {
                    // A file that loads no runner module is weighed as a
                    // Vitest globals file, then as a Jest one.
                    vitest_config_selection
                        .unselected(
                            &options.root,
                            relative,
                            &source_cache,
                            false,
                            &workspace_test_loads,
                        )
                        .or_else(|| {
                            jest_config_selection.unselected(
                                &options.root,
                                relative,
                                &source_cache,
                                false,
                                &workspace_test_loads,
                            )
                        })
                } else {
                    None
                };
                if let Some(condition) = unselected {
                    for test in &mut tests {
                        if test.conditional_registration.is_none() {
                            test.conditional_registration = Some(condition.to_string());
                        }
                        // The same cap a guarded registration gets: reach
                        // stays, no assertion can credit an oracle.
                        test.assertions.clear();
                        test.assertion_admission = TypeScriptAssertionAdmission::Unresolved;
                    }
                }
                // One gap per guarded test, so a finding is marked partial only
                // by the guarded tests it actually relates to (review on #10456).
                for test in tests
                    .iter()
                    .filter(|test| test.conditional_registration.is_some())
                {
                    conditional_registration_gaps.push(TypeScriptConditionalCreditGap {
                        file: relative.to_path_buf(),
                        sample_line: test.line,
                        condition: test.conditional_registration.clone().unwrap_or_default(),
                        sites: Vec::new(),
                    });
                }
                if let Some(local) = &facts.export_facts.plain_require_local {
                    plain_require_locals.insert(relative.clone(), local.clone());
                }
                if source.contains("node:test") {
                    files_naming_node_test.insert(relative.clone());
                }
                if tests.first().is_some_and(|test| {
                    test.imports_in_file.iter().any(|import| {
                        import.source == "ubqtest" && import.imported.as_deref() == Some("test")
                    })
                }) {
                    ubq_test_files.insert(relative.clone());
                }
                let registrations = node_test_registration_lines(relative, source, &tests);
                if !registrations.is_empty() {
                    node_test_lines.insert(relative.clone(), registrations);
                }
                if pnpm_root_vitest.is_some() {
                    runner_imports.insert(relative.clone(), package::TestRunnerImport::of(&tests));
                }
                if workspace_vitest.is_some() {
                    let lines = direct_vitest_lines(source, &tests);
                    if !lines.is_empty() {
                        vitest_lines.insert(relative.clone(), lines);
                    }
                }
                // #21818: `tsd` and Vitest type tests are compiled, never run,
                // so no change to what the code does can fail one.
                if !runner_test_exclude::is_type_test_file(relative) {
                    all_tests.extend(tests);
                }
            } else {
                // #10071/#10044: owners came out of the same single parse as
                // the parse check; the process-lifetime cache lets an LSP
                // session re-save without re-parsing the whole workspace.
                // Test extraction is cached separately (#10017): only its
                // pure step, never snapshot promotion.
                if recomputed_facts && fact_store::export_facts_are_disk_independent(&facts) {
                    pending_fact_stores.push(PendingFactStore::facts_only(fact_key, &facts));
                }
                export_facts_by_file.insert(relative.clone(), facts.export_facts.clone());
                all_owners.extend(facts.owners.clone());
                if changed_paths.contains(&normalized_path(relative)) {
                    changed_object_methods.extend(facts.phase_two.object_methods.clone());
                }
            }
        }

        // #10725: flush the envelopes this run recomputed — one content-keyed
        // envelope per file, after parsing so the writes never interleave
        // with it. Store failures disclose as counters, never as a failed run.
        for PendingFactStore {
            key,
            facts,
            test_extraction,
            partial_extraction,
        } in pending_fact_stores
        {
            match fact_store.store(
                &key,
                &facts,
                test_extraction.as_ref(),
                partial_extraction.as_ref(),
            ) {
                Ok(true) => fact_cache_stats.stores += 1,
                Ok(false) => {}
                Err(_) => fact_cache_stats.store_errors += 1,
            }
        }

        // Build the bounded re-export index from all non-test workspace files
        // (RIPR-SPEC-0095). The index enables crediting tests that reach the owner
        // through `export { N } from` / `export * from` barrel chains.
        // Sources come from the Phase-1 cache so each file is read once per run.
        let mut reexport_index = ReExportIndex::build_with_known_facts(
            &workspace_files,
            &source_cache,
            &options.root,
            alias_map_ref,
            // #17705: a runner-included test is not a barrel either.
            is_test,
            &export_facts_by_file,
        );

        // Setup mocks affect module resolution for every test under their config.
        // Track local registrations separately for finding-level guidance.
        let (mut local_mock_counts, blocked_by_setup) = setup_file_mocks::apply_setup_file_mocks(
            &options.root,
            &workspace_files,
            &source_cache,
            &mut all_tests,
        );
        // A runner alias onto a stub replaces the module the same way (#20821).
        runner_alias_stubs::apply_runner_alias_stubs(
            &options.root,
            &workspace_files,
            &source_cache,
            alias_map_ref,
            &mut all_tests,
            &mut local_mock_counts,
        );
        reexport_index.index_default_spies(&all_tests, &source_cache, alias_map_ref, &options.root);
        reexport_index.index_own_default_namespaces(
            &all_tests,
            &source_cache,
            alias_map_ref,
            &options.root,
        );

        // The methods of a changed object literal are no owners of the file, so
        // they are read on their own (#21708).
        if !changed_object_methods.is_empty() {
            loaded_module_prototype_writes::apply_loaded_module_prototype_writes(
                &options.root,
                &workspace_files,
                &source_cache,
                &changed_object_methods,
                &changed_paths,
                &mut all_tests,
            );
        }
        // A member a loaded module replaces on a class it imports is replaced
        // for every test of the loading file, exactly like a replacement in
        // the test's own file (#18873, #22263).
        loaded_module_prototype_writes::apply_loaded_module_prototype_writes(
            &options.root,
            &workspace_files,
            &source_cache,
            &all_owners,
            &changed_paths,
            &mut all_tests,
        );
        // The same for one that an imported helper replaces on the object it
        // is handed (#23001). Only its import resolution is read.
        handed_object_writes::apply_handed_object_writes(
            &offpath_mocks::ModuleGraphInputs {
                workspace_files: &workspace_files,
                sources: &source_cache,
                alias_map: alias_map_ref,
                workspace_root: Some(&options.root),
                aliases_modeled: false,
            },
            &all_owners,
            &changed_paths,
            &mut all_tests,
        );

        let classes = related_tests::ExportedClasses::from_owners(&all_owners);
        reexport_index.prune_absent_class_imports(
            &mut all_tests,
            &plain_require_locals,
            &classes,
            &options.root,
        );

        // A named import of `export * as ns from` reads as the namespace import
        // it binds (RIPR-SPEC-0095).
        reexport_index.rewrite_namespace_reexport_imports(
            &mut all_tests,
            alias_map_ref,
            Some(&options.root),
        );

        // A named import of a class through a re-export barrel reads as the
        // direct import of the declaring module (#13592 B3).
        reexport_index.rewrite_class_barrel_imports(
            &mut all_tests,
            &classes,
            alias_map_ref,
            Some(&options.root),
        );

        // A member called on an ES namespace import of a barrel resolves
        // through the same chain a named import follows (#15923).
        reexport_index.record_barrel_namespace_members(
            &mut all_tests,
            alias_map_ref,
            Some(&options.root),
        );

        // A second binding of an owner's module through a barrel counts for
        // RIPR-SPEC-0243 rule 5 like one that names the module (#14083 A4).
        reexport_index.record_barrel_reached_modules(
            &mut all_tests,
            alias_map_ref,
            Some(&options.root),
        );

        // An asserted `result.current` of a Testing Library `renderHook` reads
        // as the hook call it holds (RIPR-SPEC-0243 rule 30, #21694).
        render_hook_result::apply(&options.root, &source_cache, &mut all_tests);

        // #18359: a test that loads modules by a computed path may reach any
        // module under its directory, so an owner one of them imports reads
        // unknown instead of `no_static_path`. Sorted for a stable report.
        let mut sources: Vec<(&PathBuf, &str)> = source_cache
            .iter()
            .map(|(file, source)| (file, source.as_str()))
            .collect();
        sources.sort_by(|left, right| left.0.cmp(right.0));
        let test_sources: Vec<(&PathBuf, &str)> = sources
            .iter()
            .copied()
            .filter(|(file, _)| is_test_file(file))
            .collect();
        let computed_load_reach = computed_module_loads::ComputedLoadReach::build(
            test_sources.iter().copied(),
            // Fixture modules under a `test/` directory count as test
            // files by path; a loader reaches them all the same.
            sources.iter().copied(),
        );
        let skipping_tests = skipped_calls::SkippingTests::new(test_sources);
        // #21707: tests of build output ripr could not tie to its source.
        let untied_build_loads = {
            let by_module: std::collections::HashMap<String, (&Path, &str)> = source_cache
                .iter()
                .map(|(file, source)| {
                    let module = strip_typescript_module_extension(&normalized_path(file));
                    (module, (file.as_path(), source.as_str()))
                })
                .collect();
            build_output::UntiedBuildLoads::build(
                &options.root,
                all_tests
                    .iter()
                    .map(|test| (test.file.as_path(), &test.imports_in_file[..])),
                |module| by_module.get(module).copied(),
            )
        };
        // #13592: an owner of a changed file that no test calls directly is
        // also reached through exports of OTHER modules that call it by an
        // imported binding. Resolved only for changed files, through the
        // re-export index's import identity, and bounded like the
        // same-module caller chain. An owner past the fan-in limit gets none
        // and its finding discloses the limit.
        // #17574: the import graph a related test's module mock is checked
        // against before it limits a changed owner.
        let module_graph = offpath_mocks::ModuleGraphInputs {
            workspace_files: &workspace_files,
            sources: &source_cache,
            alias_map: alias_map_ref,
            workspace_root: Some(&options.root),
            // Only tsconfig `paths` are modelled. A bundler or runner alias
            // (`@data` -> src/store.ts) can name any module, so its presence
            // makes every unresolved bare specifier unknown (#18253 review).
            aliases_modeled: options.resolve_tsconfig_paths
                && alias_load_gap.is_none()
                && !gap_reach::has_hidden_resolution(&options.root, alias_map_ref),
        };
        let caller_reach = caller_reach::CallerReachIndex::for_tests(&module_graph, &all_tests);
        // #21469: a file no test names (a setup file, a helper, a module the
        // owner calls) may replace `Math.floor` for the whole run. Each file
        // with tests of its own is read where its assertion is.
        let (math_in_test_files, math_in_other_files): (Vec<&String>, Vec<&String>) = {
            let with_tests: std::collections::HashSet<&Path> =
                all_tests.iter().map(|test| test.file.as_path()).collect();
            let (mut tested, mut other) = (Vec::new(), Vec::new());
            for (file, source) in &source_cache {
                if !source.contains("Math") {
                    continue;
                }
                if with_tests.contains(file.as_path()) {
                    tested.push(source);
                } else {
                    other.push(source);
                }
            }
            (tested, other)
        };
        // Masking these files is most of the cost, so they are read on
        // several threads.
        let any_replaces_math = |sources: &[&String]| {
            fact_prefetch::any_in_parallel(sources, prefetch_workers, |source| {
                literal_eval::may_replace_math(source)
            })
        };
        let math_patched_elsewhere = any_replaces_math(&math_in_other_files);
        let mut cross_module_fan_in_limited = FanInLimitedOwners::new();
        for owner in &mut all_owners {
            if owner.class_name.is_none()
                && changed_paths.contains(&normalized_path(&owner.file))
                && !reexport_index.is_empty_outbound()
            {
                let cross =
                    reexport_index.cross_module_entries(owner, alias_map_ref, Some(&options.root));
                if cross.over_fan_in_limit {
                    cross_module_fan_in_limited.insert((
                        owner.file.clone(),
                        owner.name.clone(),
                        owner.start_line,
                    ));
                }
                if !cross.entries.is_empty() {
                    owner.module_entries.extend(cross.entries);
                    owner.module_entries.sort();
                }
            }
        }

        // #20700: a test that loads a `.vue` or `.svelte` file may reach any
        // module that component imports.
        let unread_components = unread_components::UnreadComponents::new(
            &module_graph,
            all_tests.iter().map(|test| {
                let mocks = test.mocks_in_file.iter().map(|mock| mock.specifier());
                (test.file.as_path(), mocks.collect())
            }),
        );

        // #15924: a changed ordinary method or getter is also reached on an
        // instance of a class that inherits it unchanged. Resolved only for
        // changed files, through the re-export index's import identity.
        for owner in &mut all_owners {
            if owner.class_name.is_some() && changed_paths.contains(&normalized_path(&owner.file)) {
                let subclasses =
                    reexport_index.inheriting_subclasses(owner, alias_map_ref, Some(&options.root));
                if !subclasses.is_empty() {
                    owner.module_entries.extend(subclasses);
                    owner.module_entries.sort();
                }
            }
        }

        // #10028: invert the test corpus once so each owner's relation scans
        // (pass-1 candidates, module-entry union, the two named-limitation
        // passes) pre-filter by body-name / import-shape / re-export-exposure
        // keys instead of scanning every workspace test per owner.
        let mut relation_index = relation_index::RelationIndex::build(&all_tests, &reexport_index);
        relation_index.local_mock_counts = local_mock_counts;

        // Phase 2: for each accepted changed file, classify each changed
        // line that falls inside an owner.
        let named_object_sites = named_object_calls::collect(
            &source_cache,
            &changed_paths,
            &reexport_index,
            alias_map_ref,
            &options.root,
            &is_test,
        );
        let mut findings: Vec<Finding> = Vec::new();
        // Enum-member findings carry no probe owner, but their id was minted
        // over an `Enum::Member` identity; collision ranking needs it (#10349).
        let mut minted_owners: std::collections::HashMap<usize, String> = Default::default();
        let mut changed_count: usize = 0;
        // Per-output-language tally (#2103 review): this adapter covers
        // typescript (.ts/.tsx/.mts/.cts) and javascript (.js/.jsx/.mjs/.cjs),
        // so the summary must not attribute JS files to typescript.
        let mut changed_typescript: usize = 0;
        let mut changed_javascript: usize = 0;
        // Whether any finding in this diff was classified against the
        // TypeScript test index: an owner-backed TS/JS finding, or a Bun
        // cross-language finding. Partial test extraction is disclosed only
        // then (#4261); an ownerless, import-only or deletion-only TS change
        // never reads the index.
        let mut test_index_consumed = false;
        // A Rust change related to TypeScript tests through the Bun bridge is
        // not reachable by TypeScript imports, so it keeps the workspace-wide
        // partial-extraction disclosure (#10436).
        let mut cross_language_consumed = false;
        let changes = std::sync::Arc::new(mock_payload_guard::Changes::of(changed_files));
        // #18053: changed test files, and whether any other accepted file
        // changed (production, declaration, or excluded/generated). Only an
        // all-test change is named as evidence only.
        let mut evidence_only_files: Vec<String> = Vec::new();
        let mut any_non_evidence_file = false;
        let mut known_elsewhere = None;
        let math_patched_somewhere = std::cell::OnceCell::new();
        // #21412: a file only a type checker reads asks for no test, and its
        // own `test()` calls earn no credit, so it is not a test file. A
        // workspace that was not read completely may hold an importer.
        let type_check_only = if workspace_read_complete {
            type_check_files::type_check_only_files(
                changed_files.iter().map(|changed| changed.path.as_path()),
                &workspace_files,
                &source_cache,
                is_test,
                alias_map_ref,
                &options.root,
            )
        } else {
            std::collections::BTreeSet::new()
        };
        for changed in changed_files {
            for added in &changed.added_lines {
                if let Some(finding) = bun_cross_language_finding_for_changed_rust_line(
                    &changed.path,
                    added.line,
                    &added.text,
                    &all_tests,
                    &options.root,
                    None,
                ) {
                    test_index_consumed = true;
                    cross_language_consumed = true;
                    findings.push(finding);
                }
            }
            // Excluded subtrees (node_modules, dist, build, coverage, vendor,
            // __generated__) and `*.generated.*` files are skipped BEFORE
            // counting (#3743). The workspace walk prunes the same trees, so
            // no facts can back a changed file under one of them. Counting it
            // would put an uninspected file in the report denominator.
            if !TypeScriptAdapter.accepts_path(&changed.path)
                || typescript_adapter_excludes_path(
                    &changed.path,
                    handwritten,
                    excluded_file_patterns,
                )
            {
                any_non_evidence_file |= TypeScriptAdapter.accepts_path(&changed.path);
                continue;
            }
            changed_count += 1;
            match output_language_for(&changed.path) {
                DomainLanguageId::JavaScript => changed_javascript += 1,
                _ => changed_typescript += 1,
            }
            // Skip test-file changes for finding generation; classifier
            // operates on production owners. Test file edits are still
            // counted in the file tally.
            if is_test(&changed.path) {
                if runner_test_exclude::is_name_only_runtime_test_file(&changed.path)
                    && source_by_normalized
                        .get(&normalized_path(&changed.path))
                        .is_some_and(|source| !runner_test_exclude::looks_like_test_source(source))
                {
                    // #17556: read as a test by its name alone, so it may be
                    // production code; it is never vouched for as test-only.
                    name_only_test_skips.push(changed.path.clone());
                    any_non_evidence_file = true;
                    continue;
                }
                evidence_only_files.push(changed.path.to_string_lossy().replace('\\', "/"));
                continue;
            }
            if type_check_only.contains(&normalized_path(&changed.path)) {
                evidence_only_files.push(changed.path.to_string_lossy().replace('\\', "/"));
                continue;
            }
            any_non_evidence_file = true;
            // Declaration files are counted but never probed: they are
            // type-only and have no runtime behavior a test could observe.
            if is_typescript_declaration_file(&changed.path) {
                continue;
            }

            let private_boundaries = source_by_normalized
                .get(&normalized_path(&changed.path))
                .map(|source| {
                    unsupported_private_member_ranges(
                        &changed.path,
                        source,
                        &options.root,
                        alias_map_ref,
                    )
                })
                .unwrap_or_default();
            // Owner-extraction gap detection (#4104-A): a changed line inside
            // an owner shape the extractor does not index produces NO finding
            // below, so this bounded disclosure is the only honest signal.
            if let Some(source) = source_by_normalized.get(&normalized_path(&changed.path)) {
                // An edited trailing comment runs identically (#10706), so it
                // is no unread behavior either (#20705).
                let mut comment_only =
                    comment_whitespace_only::trailing_comment_only_lines(changed, source);
                comment_only.extend(comment_whitespace_only::comment_only_lines(
                    changed,
                    source,
                    comment_whitespace_only::reconstruct_old_source(
                        source,
                        &changed.added_lines,
                        &changed.removed_lines,
                    )
                    .as_deref(),
                ));
                let changed_lines: Vec<usize> = changed
                    .added_lines
                    .iter()
                    .map(|added| added.line)
                    .filter(|line| !comment_only.contains(line))
                    .chain(
                        changed
                            .removed_lines
                            .iter()
                            .map(|removed| removed.new_side_line)
                            .filter(|line| {
                                inside_private_member_boundary(&private_boundaries, *line)
                            }),
                    )
                    .collect();
                let detect = |lines: &[usize]| {
                    detect_owner_extraction_gap(
                        &changed.path,
                        source,
                        lines,
                        &options.root,
                        alias_map_ref,
                    )
                };
                let mut gap = detect(&changed_lines);
                // An edited annotation or modifier leaves the field's value
                // as it was (#20705).
                if gap
                    .as_ref()
                    .is_some_and(|gap| gap.shape == class_field_values::FIELD_INITIALIZER_SHAPE)
                {
                    let unchanged = class_field_values::unchanged_field_lines(changed, source);
                    if !unchanged.is_empty() {
                        let lines: Vec<usize> = changed_lines
                            .into_iter()
                            .filter(|line| !unchanged.contains(line))
                            .collect();
                        gap = detect(&lines);
                    }
                }
                owner_extraction_gaps.extend(gap);
            }
            // The gap disclosure above is file-level; a changed enum member
            // also earns its own limited finding so the edit is not silent
            // (#9436).
            let enum_member_lines = source_by_normalized
                .get(&normalized_path(&changed.path))
                .map(|source| {
                    let changed_lines: Vec<usize> =
                        changed.added_lines.iter().map(|added| added.line).collect();
                    changed_enum_member_lines(
                        &changed.path,
                        source,
                        &changed_lines,
                        &options.root,
                        alias_map_ref,
                    )
                })
                .unwrap_or_default();

            // Resolve package/workspace discovery facts for this changed file.
            // Evidence lines are injected into every finding generated below
            // so that the rendering layer (typescript_preview_card) and the
            // next-PR runner-inference step can consume them without re-reading
            // the filesystem.
            let pkg_discovery = resolve_package_discovery(&changed.path, &options.root);
            let discovery_evidence = pkg_discovery.evidence_lines();

            if let Some(limit) = parse_limit_for_file(&changed.path, &parse_limits) {
                if let Some(added) = changed.added_lines.first() {
                    let mut finding =
                        unsupported_syntax_finding(&changed.path, added.line, &added.text, limit);
                    finding.evidence.extend(discovery_evidence.clone());
                    findings.push(finding);
                }
                continue;
            }
            // A decorator on the line above a method is invisible to the
            // one-line annotation-only check, so any decorator in the file
            // keeps method lines probed (#4282).
            let file_has_decorators = source_by_normalized
                .get(&normalized_path(&changed.path))
                .is_none_or(|source| {
                    // Fast path: no '@' byte at all means no line can start
                    // with one; only pay the line-anchored scan when the
                    // byte is present (a full `lines()` walk on a multi-MB
                    // file runs per changed file).
                    source.contains('@')
                        && source
                            .lines()
                            .any(|line| line.trim_start().starts_with('@'))
                });
            // Ambient declarations are type-only; their lines are found from
            // the syntax tree, since `declare` is also a legal runtime
            // identifier and can start a line inside a template literal.
            let ambient = source_by_normalized
                .get(&normalized_path(&changed.path))
                .map(|source| {
                    ambient_declaration_lines(&changed.path, source, &options.root, alias_map_ref)
                })
                .unwrap_or_default();
            // Comment text is no probe, and the body rows of a block comment
            // are comment text whatever they start with (#15913).
            let new_source = source_by_normalized
                .get(&normalized_path(&changed.path))
                .map(|source| source.as_str());
            let old_source = new_source.and_then(|source| {
                comment_whitespace_only::reconstruct_old_source(
                    source,
                    &changed.added_lines,
                    &changed.removed_lines,
                )
            });
            let comment_only = new_source
                .map(|source| {
                    comment_whitespace_only::comment_only_lines(
                        changed,
                        source,
                        old_source.as_deref(),
                    )
                })
                .unwrap_or_default();
            let added_without_code = deleted_lines::added_lines_without_code(changed, new_source);
            let removed_without_code =
                deleted_lines::removed_lines_without_code(changed, old_source.as_deref());
            let is_probe_candidate = |line: usize, text: &str| {
                !should_ignore_typescript_changed_line(text)
                    && !added_without_code.contains(&line)
                    && !ambient
                        .iter()
                        .any(|(start, end)| (*start..=*end).contains(&line))
            };
            let versions = source_by_normalized
                .get(&normalized_path(&changed.path))
                .and_then(|source| {
                    let old = comment_whitespace_only::reconstruct_old_source(
                        source,
                        &changed.added_lines,
                        &changed.removed_lines,
                    )?;
                    Some(result_reach::Versions::new(
                        old.into(),
                        source.as_str().into(),
                    ))
                });
            let removed_texts: Vec<&str> = changed
                .removed_lines
                .iter()
                .map(|removed| removed.text.as_str())
                .collect();
            // #10021: the per-line classifier used to scan the workspace
            // owner vec for every changed line — O(changed lines x workspace
            // owners), allocation-free per step only after the alloc-free
            // file compare, still ~140 s for 10k lines in a 100k-owner file.
            // `FileOwnerPlan` resolves against a per-file owner group in
            // O(log file owners) per line for the common start-monotonic
            // group, and falls back to the old extraction-order linear scan
            // when a normalized-path collision or extraction quirk inverts
            // the group (#10024 review).
            let changed_norm = normalized_path(&changed.path);
            // #10021 (memoization half): the four per-owner `all_tests` scans
            // in the classifier depend on the owner, never on the changed
            // line. Key them by the owner's index within this changed file's
            // `FileOwnerPlan` — unique per owner within the file — so a file
            // with many changed lines — and the deleted-lines pass —
            // computes each scan once per owner instead of once per line,
            // without cloning the owner's file and name Strings for every
            // HashMap key.
            let mut owner_contexts: std::collections::HashMap<usize, OwnerLineContext<'_>> =
                std::collections::HashMap::new();
            // #13827: removed lines that could have thrown the old side's
            // error, read once per changed file for the message pin.
            let removed_throw_candidates: Vec<String> = changed
                .removed_lines
                .iter()
                .filter(|removed| removed_line_may_throw(&removed.text))
                .map(|removed| removed.text.trim().to_string())
                .collect();
            let owner_plan = FileOwnerPlan::build(
                all_owners
                    .iter()
                    .filter(|owner| normalized_path_eq(&owner.file, &changed_norm))
                    .cloned()
                    .collect(),
            );
            // Every removed line of a replacement block shares the new-side
            // line where the added run starts, so matching on that coordinate
            // alone finds an old line only for the run's first added line
            // (#7524). The three guards below read the old line from one
            // pairing: by position in an even block, by content in an uneven
            // one, by coordinate where a removed line interrupts the run.
            // An added run made only of comments, blank lines and lone
            // brackets replaced nothing: the code it stands on was deleted.
            // Its lines pair with nothing, so the removed line keeps its own
            // base-side record instead of leaving no record at all (#15913).
            let mut counterparts = changed.aligned_counterparts();
            if !counterparts.is_empty() {
                let codeless = changed
                    .added_lines_in_quiet_runs(|added| added_without_code.contains(&added.line));
                counterparts.retain(|added_line, _| !codeless.contains(added_line));
            }
            let counterparts = counterparts;
            let first_finding_of_file = findings.len();
            // #20251: an unexported name renamed throughout this file.
            let renamed_lines = private_rename::private_rename_lines(
                changed,
                &counterparts,
                source_by_normalized
                    .get(&changed_norm)
                    .map(|source| source.as_str()),
            );
            // #21212: added lines that replaced nothing and do nothing by
            // themselves would repeat the finding of the line they belong to.
            let inert_lines = source_by_normalized
                .get(&changed_norm)
                .map(|source| {
                    let on_disk: Vec<&str> = source.lines().collect();
                    // Code that the diff only moved or re-indented is old: the
                    // line that opens a block around it is the change.
                    let removed: std::collections::BTreeSet<&str> = changed
                        .removed_lines
                        .iter()
                        .map(|removed| removed.text.trim())
                        .filter(|text| text.contains(char::is_alphanumeric))
                        .collect();
                    let new_lines = changed
                        .added_lines
                        .iter()
                        .filter(|added| !counterparts.contains_key(&added.line))
                        .filter(|added| !removed.contains(added.text.trim()))
                        // A diff that does not match the file reads no line.
                        .filter(|added| {
                            added
                                .line
                                .checked_sub(1)
                                .and_then(|index| on_disk.get(index))
                                .is_some_and(|text| text.trim() == added.text.trim())
                        })
                        .map(|added| added.line)
                        .collect();
                    inert_new_lines::inert_new_lines(
                        &changed.path,
                        source,
                        new_lines,
                        file_has_decorators,
                    )
                })
                .unwrap_or_default();
            // #18988 evaluates one owner before and after its guard changes.
            // Other owners may change independently, but no insertion,
            // deletion or ambiguous pairing may move the owner's lines.
            let code_added_count = changed
                .added_lines
                .iter()
                .filter(|added| !added_without_code.contains(&added.line))
                .count();
            let code_removed_count = changed
                .removed_lines
                .iter()
                .filter(|removed| !removed_without_code.contains(&removed.line))
                .count();
            let executable_counterparts: Vec<_> = counterparts
                .iter()
                .filter(|(added_line, removed)| {
                    !added_without_code.contains(added_line)
                        && !removed_without_code.contains(&removed.line)
                })
                .map(|(&added_line, removed)| (added_line, removed))
                .collect();
            let replacements_only = executable_counterparts.len() == code_added_count
                && executable_counterparts.len() == code_removed_count
                && executable_counterparts
                    .iter()
                    .all(|(line, removed)| *line == removed.line);
            let mut old_file: Option<Option<old_owner::OldFile>> = None;
            let changed_line_runs =
                std::rc::Rc::new(classifier::entry_differential::ChangedLineRuns {
                    added: changed.added_lines.iter().map(|added| added.line).collect(),
                    removed: changed
                        .removed_lines
                        .iter()
                        .map(|removed| (removed.new_side_line, removed.text.clone()))
                        .collect(),
                });
            let mut multiline_lines: Option<Option<MultilineRanges>> = None;
            let mut type_lines: Option<Option<type_only_lines::TypeOnlyLines>> = None;
            // #11250: one facts lookup and one line-table build per
            // changed file, not per added line. `file_facts_cached`
            // re-hashes the whole source for its key on every call and
            // `lines().nth(n)` re-scans from the file start, so per-line
            // calls cost O(changed lines x file bytes); the facts cache
            // itself already avoids re-parsing, and the phase-2 consumers
            // above have already warmed it for this file. Parse-error
            // files yield no facts, so the classifier keeps its
            // line-text fallback exactly as before.
            let ast_probe_facts = source_by_normalized.get(&changed_norm).and_then(|source| {
                let facts = extraction_cache::file_facts_cached(
                    &changed.path,
                    source,
                    &options.root,
                    alias_map_ref,
                )
                .ok()
                .filter(|facts| facts.parse_error.is_none())?;
                Some((source.lines().collect::<Vec<_>>(), facts))
            });
            // #12459: both versions of the file, rebuilt at most once.
            let mut changed_module = None;
            let mut guard_changes = ast_probe_facts.as_ref().and_then(|_| {
                let source = source_by_normalized.get(&changed_norm)?;
                classifier::added_guard::Changes::new(changed, source, &blocked_by_setup, |line| {
                    counterparts
                        .get(&line)
                        .is_some_and(|old| !classifier::added_guard::trivia(&old.text))
                })
            });
            // #14097: the wrapped signature of a new owner, read once per
            // changed file. A header line whose removed counterpart looks
            // like it is a changed signature, so it does not count as added
            // and the whole header keeps its probes.
            let wrapped_header_lines = ast_probe_facts
                .as_ref()
                .map(|(source_lines, _)| {
                    let added_line_numbers: std::collections::HashSet<usize> = changed
                        .added_lines
                        .iter()
                        .filter(|added| {
                            !counterparts
                                .get(&added.line)
                                .is_some_and(|removed| lines_look_alike(&removed.text, &added.text))
                        })
                        .map(|added| added.line)
                        .collect();
                    new_owner_wrapped_header_lines(
                        &changed.path,
                        &changed_norm,
                        source_lines,
                        &all_owners,
                        &removed_texts,
                        |line| added_line_numbers.contains(&line),
                        |line| {
                            changed.added_lines.iter().any(|other| {
                                other.line == line && is_probe_candidate(other.line, &other.text)
                            })
                        },
                    )
                })
                .unwrap_or_default();
            // #21212: a line that only gains or loses the comma after an
            // element runs as before.
            let separator_lines: std::collections::BTreeSet<usize> = source_by_normalized
                .get(&changed_norm)
                .map(|source| {
                    crate::analysis::diff::separator_only_lines(
                        changed,
                        source,
                        crate::domain::LanguageId::TypeScript,
                    )
                })
                .unwrap_or_default()
                .into_iter()
                .map(|(added, _)| added)
                .collect();
            // #21212: overloads, abstract members and `declare` fields are
            // erased when TypeScript compiles, so their lines hold no behavior.
            let bodiless_lines = source_by_normalized
                .get(&changed_norm)
                .map(|source| {
                    bodiless_signatures::added_bodiless_lines(changed, &counterparts, source)
                })
                .unwrap_or_default();
            // #20445: lines that differ from the old file only in type syntax
            // TypeScript erases, in a signature of any number of lines.
            let mut erased_types = source_by_normalized
                .get(&changed_norm)
                .map(|source| erased_type_lines::erased_type_lines(changed, source))
                .unwrap_or_default();
            let read_type_lines = |erased: &erased_type_lines::ErasedTypeLines| {
                let source = source_by_normalized.get(&changed_norm)?;
                let is_private =
                    |line: usize| inside_private_member_boundary(&private_boundaries, line);
                type_only_lines::TypeOnlyLines::read(
                    changed,
                    source,
                    &counterparts,
                    |line| {
                        erased.added.contains(&line.line)
                            || !is_private(line.line)
                                && is_probe_candidate(line.line, &line.text)
                                && (enum_member_lines.contains_key(&line.line)
                                    || owner_plan.owner_index_and_ref_for_line(line.line).is_some())
                    },
                    || {
                        let mut recorded = deleted_lines::recorded_removed_lines(
                            changed,
                            &counterparts,
                            Some(source.as_str()),
                            &all_owners,
                            is_private,
                        );
                        recorded.extend(&erased.removed);
                        recorded
                    },
                )
            };
            // The type's line may be the only trace of code that went away
            // beside it (`} = { k: 4 },`), as for a wrapped type below.
            if erased_types != Default::default() {
                let lines = read_type_lines(&erased_types);
                if let Some(lines) = &lines {
                    lines.keep_lines_beside_unrecorded_code(&mut erased_types);
                }
                type_lines = Some(lines);
            }
            for added in &changed.added_lines {
                if erased_types.added.contains(&added.line) {
                    continue;
                }
                if inside_private_member_boundary(&private_boundaries, added.line)
                    || bodiless_lines.contains(&added.line)
                    || separator_lines.contains(&added.line)
                {
                    continue;
                }
                let commented_header = guard_changes
                    .as_ref()
                    .and_then(|changes| changes.commented_header(added.line, &added.text));
                if !is_probe_candidate(added.line, commented_header.unwrap_or(&added.text)) {
                    continue;
                }
                if wrapped_header_lines.contains(&added.line)
                    || inert_lines.contains(&added.line)
                    || renamed_lines.contains(&added.line)
                {
                    continue;
                }
                // New-declaration guard: the opening line of a NEW function,
                // method, or arrow owner whose body carries its own added
                // lines has no behavior of its own; the body lines are the
                // probes. Probing it would ask for a discriminator no test
                // can supply. A changed signature (a counterpart that looks
                // like it, or a removed line naming the owner), a default
                // value, or a one-line body keeps its probe.
                if !counterparts
                    .get(&added.line)
                    .is_some_and(|removed| lines_look_alike(&removed.text, &added.text))
                    && is_new_owner_opening_line(
                        &changed.path,
                        &changed_norm,
                        added.line,
                        &added.text,
                        &all_owners,
                        &removed_texts,
                        |line| {
                            changed.added_lines.iter().any(|other| {
                                other.line == line && is_probe_candidate(other.line, &other.text)
                            })
                        },
                    )
                {
                    continue;
                }
                // Annotation-only guard (#4282): TypeScript erases types, so a
                // line whose removed counterpart differs only in type syntax
                // has no behavior for a test to discriminate.
                if counterparts.get(&added.line).is_some_and(|removed| {
                    is_annotation_only_signature_change(
                        &changed.path,
                        &removed.text,
                        &added.text,
                        file_has_decorators,
                    )
                }) {
                    continue;
                }
                // The same for a line inside a type that is wrapped over
                // several lines, read from both versions of the file (#21212).
                if counterparts.get(&added.line).is_some_and(|removed| {
                    type_lines
                        .get_or_insert_with(|| read_type_lines(&erased_types))
                        .as_ref()
                        .is_some_and(|lines| lines.only_a_type_changed(removed.line, added.line))
                }) {
                    continue;
                }
                // An edited note inside the line runs identically (#22971).
                if comment_only.contains(&added.line) {
                    continue;
                }
                let old_line_text = counterparts
                    .get(&added.line)
                    .map(|removed| removed.text.as_str());
                // Trailing-comment / trailing-whitespace guard (#10706): the
                // same statement with a `//` comment or trailing space added
                // runs identically, so there is no behavior delta and no
                // probe; the gap id and discriminator would otherwise embed
                // the comment text. Fails closed without a parse of the file
                // or inside a construct that crosses a line break.
                if let (Some(old), Some(removed)) = (old_line_text, counterparts.get(&added.line))
                    && old != added.text
                    && infection_shape::same_executable_text(old, &added.text)
                {
                    // Multiline-construct ranges of the new file and of the
                    // reconstructed old file; either missing means no guard.
                    let ranges = multiline_lines.get_or_insert_with(|| {
                        let source = source_by_normalized.get(&changed_norm)?;
                        let old_source = comment_whitespace_only::reconstruct_old_source(
                            source,
                            &changed.added_lines,
                            &changed.removed_lines,
                        )?;
                        Some((
                            comment_whitespace_only::multiline_construct_lines(
                                &changed.path,
                                source,
                            )?,
                            comment_whitespace_only::multiline_construct_lines(
                                &changed.path,
                                &old_source,
                            )?,
                        ))
                    });
                    if ranges.as_ref().is_some_and(|(new_ranges, old_ranges)| {
                        comment_whitespace_only::is_trailing_comment_or_whitespace_only_change(
                            old,
                            &added.text,
                            (added.line, new_ranges),
                            (removed.line, old_ranges),
                        )
                    }) {
                        continue;
                    }
                }
                let line_owner = owner_plan.owner_index_and_ref_for_line(added.line);
                // A method of the owner's object literal is read first, when a
                // test calls it through the object (#21708).
                let method = line_owner
                    .zip(ast_probe_facts.as_ref())
                    .and_then(|((_, owner), (_, facts))| {
                        object_methods::method_at(
                            &facts.phase_two.object_methods,
                            owner,
                            added.line,
                        )
                    })
                    .map(|(at, method)| (owner_plan.owners().len() + at, method));
                let resolved_finding = object_methods::finding_of_line(
                    line_owner,
                    method,
                    &object_methods::Edit {
                        file: changed,
                        line: added.line,
                        new: &added.text,
                        old: old_line_text,
                        module: source_by_normalized
                            .get(&changed_norm)
                            .map(|source| source.as_str()),
                        methods: ast_probe_facts
                            .as_ref()
                            .map_or(&[], |(_, facts)| &facts.phase_two.object_methods),
                        tests: &all_tests,
                        sources: &source_cache,
                        aliases: alias_map_ref,
                        root: &options.root,
                    },
                    |(owner_idx, owner)| {
                        // Memoize per-owner line context by the owner's plan
                        // index: unique within this changed file, so the key
                        // needs no cloned Strings.
                        let context = owner_contexts.entry(owner_idx).or_insert_with(|| {
                            let mut context = changed_owner_line_context(
                                owner,
                                &all_tests,
                                &options.root,
                                &reexport_index,
                                &relation_index,
                                OwnerReachLimits {
                                    unread_components: &unread_components,
                                    fan_in_limited: &cross_module_fan_in_limited,
                                    computed_load_reach: &computed_load_reach,
                                    caller_reach: &caller_reach,
                                    untied_build_loads: &untied_build_loads,
                                    math_patched_elsewhere,
                                    skipping_tests: &skipping_tests,
                                },
                                &module_graph,
                            );
                            context.changed_module = changed_module
                                .get_or_insert_with(|| {
                                    added_guard_witness::ChangedModule::with_added_guard(
                                        source_by_normalized.get(&changed_norm)?,
                                        changed,
                                    )
                                    .map(std::sync::Arc::new)
                                })
                                .clone();
                            context.added_guard = guard_changes.as_mut().and_then(|changes| {
                                classifier::added_guard::Guard::read(
                                    owner,
                                    changes,
                                    context.changed_module.as_deref(),
                                    &source_by_normalized,
                                    &context.related_candidates,
                                    alias_map_ref,
                                    &options.root,
                                )
                                .map(std::sync::Arc::new)
                            });
                            context.single_line_replacement = matches!(
                                (changed.added_lines.as_slice(), changed.removed_lines.as_slice()),
                                ([added], [removed]) if added.line == removed.new_side_line
                            );
                            context.versions.clone_from(&versions);
                            context.changes = changes.clone();
                            context.single_owner_replacement = replacements_only
                                && owner.start_line <= owner.end_line
                                && counterparts
                                    .range(owner.start_line..=owner.end_line)
                                    .filter(|(line, _)| !added_without_code.contains(line))
                                    .take(2)
                                    .count()
                                    == 1;
                            context.changed_line_runs =
                                Some(std::rc::Rc::clone(&changed_line_runs));
                            context.owner_brace_structure_changed = changed
                                .added_lines
                                .iter()
                                .filter(|line| {
                                    owner.start_line <= line.line && line.line <= owner.end_line
                                })
                                .any(|line| {
                                    probe_shape::is_brace_structure_changed_line(&line.text)
                                })
                                || changed
                                    .removed_lines
                                    .iter()
                                    .filter(|line| {
                                        owner.start_line <= line.line && line.line <= owner.end_line
                                    })
                                    .any(|line| {
                                        probe_shape::is_brace_structure_changed_line(&line.text)
                                    });
                            context.old_owner = old_file
                                .get_or_insert_with(|| {
                                    let source = source_by_normalized.get(&changed_norm)?;
                                    let (_, facts) = ast_probe_facts.as_ref()?;
                                    old_owner::OldFile::read(changed, source, &facts.owners, || {
                                        *math_patched_somewhere.get_or_init(|| {
                                            math_patched_elsewhere
                                                || any_replaces_math(&math_in_test_files)
                                        })
                                    })
                                })
                                .as_ref()
                                // It knows no methods of object literals.
                                .filter(|_| {
                                    line_owner.is_some_and(|(line_idx, _)| line_idx == owner_idx)
                                })
                                .map(|file| {
                                    let elsewhere = known_elsewhere.get_or_insert_with(|| {
                                        old_owner::known_elsewhere(changed_files, &all_owners)
                                    });
                                    file.owner(owner, elsewhere)
                                })
                                .unwrap_or_default();
                            context.removed_lines_keep_names =
                                throw_reach::removed_lines_keep_names(
                                    &owner.name,
                                    &changed.removed_lines,
                                    &removed_without_code,
                                );
                            // One gap keeps one id, whichever tests exist.
                            context.identity_owner = line_owner
                                .filter(|(line_idx, _)| *line_idx != owner_idx)
                                .map(|(_, constant)| constant.symbol_id());
                            context.several_owner_lines_changed = rewritten_owner::rewritten_body(
                                owner,
                                changed
                                    .added_lines
                                    .iter()
                                    .filter(|added| {
                                        !added.text.trim().is_empty()
                                            && !added_without_code.contains(&added.line)
                                    })
                                    .map(|added| added.line),
                            );
                            context.named_object_sites = named_object_calls::sites_for(
                                &named_object_sites,
                                owner,
                                &all_tests,
                            );
                            context
                                .removed_throw_candidates
                                .clone_from(&removed_throw_candidates);
                            context.collection_member_scan.workspace_read_complete =
                                workspace_read_complete;
                            context.changed_lines = changed
                                .added_lines
                                .iter()
                                .map(|added| added.line)
                                .chain(changed.removed_lines.iter().map(|line| line.new_side_line))
                                .collect();
                            context.ref_write = ref_write_facts(
                                owner,
                                &all_tests,
                                &context,
                                source_by_normalized
                                    .get(&changed_norm)
                                    .map(|source| source.as_str()),
                                changed,
                                &module_graph,
                            );
                            context.changed_paths = changed_files
                                .iter()
                                .map(|changed| changed.path.clone())
                                .collect();
                            context.handwritten_files.clone_from(handwritten);
                            context
                        });
                        // #22501: only the verified split/join may retain this
                        // header. Keep the full source line for the finding.
                        if commented_header.is_some()
                            && !context
                                .added_guard
                                .as_ref()
                                .is_some_and(|guard| guard.reflowed)
                        {
                            return None;
                        }
                        classify_resolved_owner(
                            &changed.path,
                            added.line,
                            &added.text,
                            old_line_text,
                            owner,
                            owner_plan.owners(),
                            context,
                            &all_tests,
                            Some(&source_cache),
                            Some(&options.root),
                            &reexport_index,
                            alias_map_ref,
                            alias_load_gap.as_ref(),
                            // #11250: an AST fact describes the source
                            // line at this number; when the changed text
                            // is not that line (a pre-change workspace, a
                            // stale diff coordinate), the fact is absent
                            // and the classifier keeps its line-text shape.
                            ast_probe_facts.as_ref().and_then(|(lines, facts)| {
                                let disk_line = lines.get(added.line.checked_sub(1)?)?;
                                if disk_line.trim() != added.text.trim() {
                                    return None;
                                }
                                facts.phase_two.probe_shape_for_line(added.line).cloned()
                            }),
                        )
                    },
                );
                if let Some(mut finding) = resolved_finding {
                    test_index_consumed = true;
                    let best_test = crate::domain::typescript_script_preview_related_test(&finding)
                        .map(|test| (test.file.clone(), test.line));
                    // #17529: the verify command runs the related test, so its
                    // package, framework and runner come from the test file's
                    // package. In a workspace the strongest test often lives in
                    // another package than the changed file (B's test imports A
                    // by package name); A's manifest may not declare B's
                    // framework at all, and A's root is not where B's test runs.
                    // The test's package carries the route only when it names
                    // tooling of its own: a framework in its manifest or in its
                    // own config files, or a `scripts.test` that takes the file
                    // argument. The analyzer's own `node --test` and Bun
                    // fallbacks do not count. A package that names no tooling
                    // does not take the route away from the package that
                    // collects its test: the changed file's package keeps the
                    // route while the related test is inside its root, and a
                    // related test in a package that stands alone keeps its own
                    // facts and names no command, because the changed file's
                    // package is not its working directory.
                    let test_package = best_test.as_ref().and_then(|(file, _)| {
                        let discovery = resolve_package_discovery(file, &options.root);
                        if discovery.package_root.is_some() {
                            Some(discovery)
                        } else {
                            None
                        }
                    });
                    let route = match (&test_package, best_test.as_ref()) {
                        (Some(discovery), Some((file, _))) => {
                            verify_route(&pkg_discovery, discovery, file, &options.root)
                        }
                        _ => VerifyRoute::ChangedPackage,
                    };
                    // #20823: `@types/node` alone does not make `node:test`
                    // the runner of a test file that never names it.
                    let names_node_test = best_test
                        .as_ref()
                        .is_none_or(|(file, _)| files_naming_node_test.contains(file));
                    let is_ubq_test = best_test
                        .as_ref()
                        .is_some_and(|(file, _)| ubq_test_files.contains(file));
                    let for_test_file = |discovery: PackageDiscovery| {
                        if is_ubq_test {
                            discovery.without_runner()
                        } else if best_test.is_some() && names_node_test {
                            discovery.for_node_test_file()
                        } else {
                            discovery.for_test_file(names_node_test)
                        }
                    };
                    let test_package = test_package.map(for_test_file);
                    let verify_discovery = match route {
                        VerifyRoute::ChangedPackage => Some(for_test_file(pkg_discovery.clone())),
                        VerifyRoute::TestPackage => test_package.clone(),
                        VerifyRoute::NoRoute => None,
                    };
                    // #17529: the root can collect a workspace member's own
                    // tests. Never override a sibling refusal or nested route.
                    let member_test = best_test
                        .as_ref()
                        .zip(test_package.as_ref())
                        .filter(|(_, local)| local.package_root == pkg_discovery.package_root);
                    let workspace_route = member_test.and_then(|((file, line), local)| {
                        let npm = workspace_vitest.as_ref().and_then(|workspace| {
                            workspace.route(local, file, &options.root, || {
                                vitest_lines
                                    .get(file)
                                    .is_some_and(|lines| lines.contains(line))
                            })
                        });
                        npm.or_else(|| {
                            pnpm_root_vitest
                                .as_ref()?
                                .route(local, file, &options.root, || {
                                    runner_imports
                                        .get(file)
                                        .copied()
                                        .unwrap_or(package::TestRunnerImport::Other)
                                })
                        })
                    });
                    let verify_discovery = workspace_route.or(verify_discovery.as_ref());
                    match verify_discovery {
                        Some(discovery) => finding.evidence.extend(discovery.evidence_lines()),
                        // No package names a runnable route: the related test's
                        // own package keeps its facts, and no command is named.
                        None => {
                            if let Some(discovery) = &test_package {
                                finding.evidence.extend(discovery.evidence_lines());
                            }
                        }
                    }
                    // Inject verify-command evidence derived from the strongest
                    // related test and the package-discovery facts already
                    // resolved above. Fail-closed: invent no command when
                    // inference returns `None`. `typescript_test_runner_unresolved`
                    // names a missing runner, so emit it only when neither a
                    // framework nor a package-manager runner resolved. An empty
                    // `related_tests` list also yields `None` (`min_by_key`
                    // over an empty iterator); that is a missing test target,
                    // not an unknown runner. When the runner is already known
                    // (`typescript_test_runner: vitest`, mocha detected, npm
                    // lockfile, …) omit the limitation rather than contradict
                    // the detected name. Do not invent a second limitation
                    // code for the no-related-test case (#7646).
                    // #21707: a test of build output runs the last build, where
                    // the repaired test can fail and a wrong one pass.
                    let runs_build = best_test
                        .as_ref()
                        .is_some_and(|(file, _)| untied_build_loads.loads_build(file));
                    let verify_discovery = verify_discovery.filter(|_| !runs_build);
                    let inferred_cmd = match verify_discovery {
                        Some(discovery) => best_test.as_ref().and_then(|(file, line)| {
                            verify_command_for_test_file(discovery, file, || {
                                node_test_lines
                                    .get(file)
                                    .is_some_and(|lines| lines.contains(line))
                            })
                        }),
                        None => None,
                    };
                    // #17346: ripr cannot confirm that a bare `node --test`
                    // loads a `.tsx`/`.jsx` file, so no command is printed;
                    // say why instead of leaving the gap unexplained.
                    let extension_blocked = inferred_cmd.is_none()
                        && verify_discovery.is_some_and(|discovery| {
                            best_test.as_ref().is_some_and(|(file, _)| {
                                package::node_test_extension_blocks_verify(discovery, file)
                            })
                        });
                    if let Some(cmd) = inferred_cmd {
                        finding
                            .evidence
                            .push(format!("typescript_verify_command: {cmd}"));
                        // The runner resolved: drop `verify_command` from the
                        // static `missing_actionability_fields` list so the JSON
                        // output does not self-contradict (claiming a field is
                        // missing while also carrying its value two lines over).
                        // Fail-closed: this path is only reached when
                        // `inferred_cmd.is_some()` — when the runner is
                        // unresolved the `missing_actionability_fields` line is
                        // left intact so consumers see the correct gap.
                        // (RIPR-SPEC cockpit delta #5 / issue #1245)
                        for ev in &mut finding.evidence {
                            if ev.starts_with("missing_actionability_fields:") {
                                *ev = remove_field_from_missing_list(ev, "verify_command");
                            }
                        }
                        finding.evidence.retain(|ev| !ev.is_empty());
                    } else if runs_build || extension_blocked {
                        if extension_blocked {
                            finding.evidence.push(format!(
                                "typescript_package_limitation: {}",
                                package::NODE_TEST_EXTENSION_UNLOADABLE
                            ));
                        }
                        // Name the one missing field the user can act on in
                        // place of the generic packet-contract reason.
                        const GENERIC: &str = "why_not_actionable: TypeScript preview has owner, related-test, oracle, and probe evidence but lacks a complete repair packet contract";
                        let why = if runs_build {
                            "it loads build output, so it checks the last build and not the source as edited; rebuild the project, then run it"
                        } else {
                            "a bare `node --test` has no JSX or `.tsx` loader and runs such a file only in a CommonJS package with no JSX or TypeScript syntax, which ripr does not check"
                        };
                        let reason = format!(
                            "no verify command is printed for `{}`: {why}",
                            best_test
                                .as_ref()
                                .map(|(file, _)| file.to_string_lossy().replace('\\', "/"))
                                .unwrap_or_default()
                        );
                        for ev in &mut finding.evidence {
                            if ev == GENERIC {
                                *ev = format!("why_not_actionable: {reason}");
                            } else if runs_build && ev.starts_with("why_not_actionable: ") {
                                ev.push_str(&format!("; {reason}"));
                            }
                        }
                    } else if let Some(discovery) = verify_discovery.or(test_package.as_ref())
                        && discovery.framework_hint.is_none()
                        && discovery.runner_hint.is_none()
                    {
                        finding.evidence.push(
                            "typescript_package_limitation: typescript_test_runner_unresolved"
                                .to_string(),
                        );
                    }
                    // The diff supplies both values. Take the binding only from the
                    // parsed head whose line matches the diff, never a renderer reread.
                    if let Some((lines, facts)) = &ast_probe_facts
                        && let Some(binding) = facts.phase_two.default_bindings.get(&added.line)
                        && lines
                            .get(added.line.saturating_sub(1))
                            .map(|line| line.trim())
                            == Some(added.text.trim())
                        && let Some(new) = standalone_decimal(&added.text)
                    {
                        // Only a lone replacement leaves the enclosing declaration
                        // unchanged on both sides. Other edits can introduce the default.
                        let previous = match (
                            changed.added_lines.as_slice(),
                            changed.removed_lines.as_slice(),
                        ) {
                            ([_], [removed]) if removed.new_side_line == added.line => {
                                standalone_decimal(&removed.text).filter(|old| *old != new)
                            }
                            _ => None,
                        };
                        let detail = previous.map_or_else(
                            || "default".to_string(),
                            |old| format!("default was {old}"),
                        );
                        finding.evidence.push(format!(
                            "{}{binding} = {new} ({detail})",
                            crate::domain::TYPESCRIPT_DEFAULT_CONTEXT_PREFIX
                        ));
                    }
                    if let Some((_, constant)) = line_owner.filter(|_| method.is_some()) {
                        minted_owners.insert(findings.len(), constant.symbol_id().0);
                    }
                    findings.push(finding);
                } else if let Some(identity) = enum_member_lines.get(&added.line) {
                    let mut finding =
                        enum_member_finding(&changed.path, added.line, &added.text, identity);
                    finding.evidence.extend(discovery_evidence.clone());
                    minted_owners.insert(findings.len(), identity.to_string());
                    findings.push(finding);
                }
            }
            let deleted = deleted_lines::deleted_line_findings(
                changed,
                &counterparts,
                &erased_types.removed,
                source_by_normalized
                    .get(&normalized_path(&changed.path))
                    .map(|source| source.as_str()),
                &all_owners,
                &findings,
                |(line, old_line), text, owner| {
                    if inside_private_member_boundary(&private_boundaries, line) {
                        return None;
                    }
                    // The wrapper's owner lookup is the span check only: the
                    // caller already resolved the sole owner this closure
                    // receives (its file matched by normalized path), so a
                    // line outside the owner's span classified nothing. Keep
                    // that guard, then share the memoized per-owner context
                    // with the added-lines pass above (#10021). The plan
                    // holds the same owner set this pass filtered by
                    // normalized path (`normalized_path_eq` is exactly
                    // `normalized_path(path) == normalized`), so the
                    // (name, start, end) identity always resolves to the
                    // plan's index for that owner — no cloned Strings.
                    if line < owner.start_line || line > owner.end_line {
                        return None;
                    }
                    let owner_idx = owner_plan.owner_index_by_span(
                        &owner.name,
                        owner.start_line,
                        owner.end_line,
                    )?;
                    let context = owner_contexts.entry(owner_idx).or_insert_with(|| {
                        let mut context = changed_owner_line_context(
                            owner,
                            &all_tests,
                            &options.root,
                            &reexport_index,
                            &relation_index,
                            OwnerReachLimits {
                                unread_components: &unread_components,
                                fan_in_limited: &cross_module_fan_in_limited,
                                computed_load_reach: &computed_load_reach,
                                caller_reach: &caller_reach,
                                untied_build_loads: &untied_build_loads,
                                math_patched_elsewhere,
                                skipping_tests: &skipping_tests,
                            },
                            &module_graph,
                        );
                        context.named_object_sites =
                            named_object_calls::sites_for(&named_object_sites, owner, &all_tests);
                        context
                            .removed_throw_candidates
                            .clone_from(&removed_throw_candidates);
                        context.collection_member_scan.workspace_read_complete =
                            workspace_read_complete;
                        context.ref_write = ref_write_facts(
                            owner,
                            &all_tests,
                            &context,
                            source_by_normalized
                                .get(&changed_norm)
                                .map(|source| source.as_str()),
                            changed,
                            &module_graph,
                        );
                        context.versions.clone_from(&versions);
                        context
                    });
                    context.deleted_line = Some(old_line);
                    let finding = classify_resolved_owner(
                        &changed.path,
                        line,
                        text,
                        None,
                        owner,
                        std::slice::from_ref(owner),
                        context,
                        &all_tests,
                        Some(&source_cache),
                        Some(&options.root),
                        &reexport_index,
                        alias_map_ref,
                        alias_load_gap.as_ref(),
                        // Old-side text has no new-side AST fact; the
                        // classifier keeps its line-text fallback (#11250).
                        None,
                    );
                    context.deleted_line = None;
                    finding
                },
            );
            for mut finding in deleted {
                test_index_consumed = true;
                finding.evidence.extend(discovery_evidence.clone());
                findings.push(finding);
            }
            // #21326: a line the diff only re-indented is not the change.
            if let Some(kept) = source_by_normalized.get(&changed_norm).and_then(|source| {
                reindented_lines::drop_reindented_line_findings(
                    changed,
                    source,
                    &counterparts,
                    &mut findings,
                    first_finding_of_file,
                )
            }) {
                minted_owners = kept
                    .iter()
                    .enumerate()
                    .filter_map(|(now, before)| Some((now, minted_owners.remove(before)?)))
                    .collect();
            }
        }
        let mut changed_files_by_language = Vec::new();
        if changed_typescript > 0 {
            changed_files_by_language.push((LanguageId::TypeScript, changed_typescript));
        }
        if changed_javascript > 0 {
            changed_files_by_language.push((LanguageId::JavaScript, changed_javascript));
        }
        let mut limitations = parse_limits
            .iter()
            .map(|limit| {
                let limitation = AnalysisLimitation::new(
                    AnalysisLimitationKind::LanguageScopeUnsupported,
                    AnalysisStage::LanguageAdapter,
                    AnalysisRecovery::new(
                        AnalysisRecoveryKind::Retry,
                        crate::analysis_outcome::TYPESCRIPT_PARSE_FAILURE_RECOVERY,
                    )?,
                )
                .with_affected_items(1)?;
                // Legal Unix names such as `C:calc.ts` are not portable DTO
                // paths. Retain the syntax limitation and source identity,
                // matching the Rust/Python fallback. Preserve path identity
                // before truncation so distinct failures cannot deduplicate
                // merely because their displayed source samples are equal.
                match limitation.clone().with_path(limit.file.to_string_lossy()) {
                    Ok(with_path) => with_path.with_detail(limit.reason.clone()),
                    Err(_) => {
                        use sha2::{Digest, Sha256};
                        let identity = Sha256::digest(limit.file.as_os_str().as_encoded_bytes());
                        let prefix = format!("source_path_sha256:{identity:x}; ");
                        let source = limit.file.to_string_lossy();
                        let source_marker = "; source: ";
                        let max_chars =
                            crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS;
                        // A parser diagnostic can include a long user-written
                        // name. Reserve a source sample before bounding it,
                        // including when the raw cause exceeds the DTO limit.
                        let reason_budget = max_chars
                            - prefix.chars().count()
                            - source_marker.len()
                            - source.chars().count().min(64);
                        let reason = limit.reason.chars().take(reason_budget).collect::<String>();
                        let source_budget = max_chars
                            - prefix.chars().count()
                            - reason.chars().count()
                            - source_marker.len();
                        let sample = source.chars().take(source_budget).collect::<String>();
                        limitation.with_detail(format!("{prefix}{reason}{source_marker}{sample}"))
                    }
                }
            })
            .collect::<Result<Vec<_>, String>>()?;
        // Unreadable CHANGED files: their added lines are never classified
        // (production) or their tests vanish from the index (test files), so
        // the diff-scoped result must name the path and the read failure
        // instead of silently dropping the file. Unreadable unchanged files
        // are counted in `skipped_files` above but stay out of the
        // diff-scoped limitation set.
        for failure in &read_failures {
            if !changed_paths
                .iter()
                .any(|changed| changed == &normalized_path(&failure.file))
            {
                continue;
            }
            limitations.push(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::LanguageScopeUnsupported,
                    AnalysisStage::LanguageAdapter,
                    AnalysisRecovery::new(
                        AnalysisRecoveryKind::Retry,
                        "Restore read access to the file (check permissions and UTF-8 encoding), then re-run the analysis.",
                    )?,
                )
                .with_path(failure.file.to_string_lossy())?
                .with_affected_items(1)?
                .with_detail(format!("read failed: {}", failure.error))?,
            );
        }
        // Partial test extraction: one typed limitation summarizing the
        // affected test files (a single file keeps its path), carrying the
        // taxonomy name so JSON consumers can key on it.
        // The index is workspace-wide, so a diff that classified nothing
        // against it (Rust-only, or TS test edits only) is not made partial by
        // test shapes it never consulted (#4261).
        // #10436: a dropped registration matters only when a test in its file
        // could be related to code this diff changed. `GapReach` answers that
        // from the file's local import closure and keeps the gap whenever it
        // cannot prove otherwise.
        let scoped_gaps: Vec<TypeScriptTestExtractionGap> = if test_index_consumed {
            let owner_names = all_owners
                .iter()
                .filter(|owner| changed_paths.contains(&normalized_path(&owner.file)))
                .flat_map(|owner| {
                    std::iter::once(owner.name.clone()).chain(owner.class_name.clone())
                })
                .collect::<Vec<_>>();
            let reach = gap_reach::GapReach::new(
                &source_by_normalized,
                &changed_paths,
                owner_names,
                alias_map_ref,
                &options.root,
                cross_language_consumed,
            );
            extraction_gaps
                .iter()
                .filter(|gap| reach.may_reach(&gap.file))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let consulted_gaps: &[_] = &scoped_gaps;
        // One summary limitation for the whole workspace-wide index, not one
        // line per unrelated test file: the gaps are not in the diff, so a
        // per-file list buried the changed-file result.
        if let Some(limitation) = test_extraction_partial_summary(consulted_gaps)? {
            limitations.push(limitation);
        }
        // Conditional assertion credit (#8714): the consultation gate is the
        // same as partial extraction, but the scope is the test files this
        // diff's findings actually credited (review): the credit consumption
        // happens in the test file holding the related test, which the diff
        // usually does not touch, so changed-path scoping would kill the
        // disclosure exactly where it matters. A gap in a test file no
        // finding relates to must not mark this analysis partial.
        let consulted_test_files: std::collections::BTreeSet<String> = findings
            .iter()
            .flat_map(|finding| finding.related_tests.iter())
            .map(|related| normalized_path(&related.file))
            .collect();
        let consulted_test_lines: std::collections::BTreeSet<(String, usize)> = findings
            .iter()
            .flat_map(|finding| finding.related_tests.iter())
            .map(|related| (normalized_path(&related.file), related.line))
            .collect();
        let consulted_credit_gaps: Vec<TypeScriptConditionalCreditGap> = if test_index_consumed {
            credit_gaps_in_consulted_tests(
                &consulted_credit_gaps(&conditional_credit_gaps, &consulted_test_files),
                &all_tests,
                &consulted_test_lines,
            )
        } else {
            Vec::new()
        };
        // #17987: sites the collector withheld (an environment condition, an
        // empty loop) are named apart from the sites that keep their credit.
        let (consulted_credit_gaps, withheld_assertion_gaps) =
            environment_gate::split_withheld_sites(consulted_credit_gaps);
        let consulted_credit_gaps: Vec<&TypeScriptConditionalCreditGap> =
            consulted_credit_gaps.iter().collect();
        if let Some(limitation) = conditional_assertion_credit_summary(&consulted_credit_gaps)? {
            limitations.push(limitation);
        }
        let withheld_assertion_gaps: Vec<&TypeScriptConditionalCreditGap> =
            withheld_assertion_gaps.iter().collect();
        if let Some(limitation) = conditional_gap_summary(
            &withheld_assertion_gaps,
            ConditionalGapKind::AssertionWithheld,
        )? {
            limitations.push(limitation);
        }
        let consulted_registration_gaps: Vec<&TypeScriptConditionalCreditGap> =
            if test_index_consumed {
                conditional_registration_gaps
                    .iter()
                    .filter(|gap| {
                        consulted_test_lines
                            .contains(&(normalized_path(&gap.file), gap.sample_line))
                    })
                    .collect()
            } else {
                Vec::new()
            };
        if let Some(limitation) = conditional_gap_summary(
            &consulted_registration_gaps,
            ConditionalGapKind::Registration,
        )? {
            limitations.push(limitation);
        }
        // Partial owner extraction (#4104-A): changed lines inside owner
        // shapes the extractor does not index produce no finding, so this
        // typed limitation replaces the silent skip.
        for gap in &owner_extraction_gaps {
            let limitation = owner_extraction_partial_limitation(gap);
            limitations.push(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::LanguageScopeUnsupported,
                    AnalysisStage::LanguageAdapter,
                    AnalysisRecovery::new(
                        AnalysisRecoveryKind::VerifySeparately,
                        static_limit::owner_extraction_partial_recovery(gap.shape),
                    )?,
                )
                .with_path(gap.file.to_string_lossy())?
                .with_affected_items(1)?
                .with_detail(format!(
                    "typescript_owner_extraction_partial: {} at {}",
                    gap.shape, limitation.sample_source
                ))?,
            );
        }
        // #17556: a changed file read as a test only by its name, with no
        // test shape in its source, may be production code that no readable
        // runner config excludes; its lines were not probed. Disclose it
        // whatever else the diff probed: gating on other files having been
        // entered let a comment-only edit elsewhere hide it (Devin on
        // #18252).
        for file in &name_only_test_skips {
            limitations.push(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::LanguageScopeUnsupported,
                    AnalysisStage::LanguageAdapter,
                    AnalysisRecovery::new(
                        AnalysisRecoveryKind::Retry,
                        "Rename the file, or set a literal Jest testMatch that excludes it, then re-run the analysis.",
                    )?,
                )
                .with_path(normalized_path(file))?
                .with_affected_items(1)?
                .with_detail(
                    "typescript_name_only_test_classification: the file was read as a test by its name alone and its source shows no test call; no readable runner config excludes it, so its changed lines were not probed",
                )?,
            );
        }

        // #20700: the findings read unknown because the only route a test may
        // take to them runs through a component file ripr does not read.
        if let Some(limitation) = unread_component_limitation(
            &unread_components
                .components_of(findings.iter().map(|finding| finding.missing.as_slice())),
        )? {
            limitations.push(limitation);
        }

        // Capped-read bounds are named limitations, never silent skips. The
        // recovery names the env knobs so operators can raise the bounds.
        // The disclosure itself is bounded (#5022): a stable-sorted sample
        // of refused paths plus one summary entry carrying the true refused
        // count, so a correctly-capped monorepo cannot emit one limitation
        // per refused file (up to the 20,000-file discovery cap).
        limitations.extend(bounded_read_limit_limitations(
            "typescript",
            read_limits
                .iter()
                .map(|limit| (normalized_path(&limit.file), limit.reason.clone()))
                .collect(),
            &changed_paths,
            "Raise RIPR_TS_MAX_FILE_READ_BYTES and/or RIPR_TS_MAX_WORKSPACE_READ_BYTES, then re-run the analysis.",
        )?);
        // An over-limit tsconfig/jsconfig fail-closes the alias map; disclose
        // the size limit so the missing alias resolution is not silent.
        if let Some((file, err)) = alias_read_limit.filter(|(_, err)| err.is_size_limit()) {
            // Limitation paths must be repository-relative: the config always
            // lives at the workspace root, so strip the root prefix.
            let relative = file
                .strip_prefix(&options.root)
                .unwrap_or(file.as_path())
                .to_string_lossy();
            limitations.push(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::LanguageScopeUnsupported,
                    AnalysisStage::LanguageAdapter,
                    AnalysisRecovery::new(
                        AnalysisRecoveryKind::IncreaseConfiguredLimit,
                        "Raise RIPR_TS_MAX_FILE_READ_BYTES, then re-run the analysis.",
                    )?,
                )
                .with_path(relative)?
                .with_affected_items(1)?
                .with_detail(err.reason())?,
            );
        }
        // An absolute (or non-normal) compilerOptions.baseUrl cannot be
        // anchored to the workspace root by single-hop resolution. The map
        // fail-closes every lookup; disclose the named limitation so the
        // missing alias resolution is not silent.
        if alias_map_ref.is_some_and(TsAliasMap::base_url_absolute) {
            limitations.push(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::LanguageScopeUnsupported,
                    AnalysisStage::LanguageAdapter,
                    AnalysisRecovery::new(
                        AnalysisRecoveryKind::Retry,
                        "Change compilerOptions.baseUrl to a workspace-relative path, then re-run the analysis.",
                    )?,
                )
                .with_path("tsconfig.json")?
                .with_affected_items(1)?
                .with_detail(
                    "typescript_base_url_absolute_unsupported: compilerOptions.baseUrl is absolute; single-hop resolution only supports workspace-relative baseUrl",
                )?,
            );
        }
        if workspace_scan.truncated {
            let source_cap = ts_workspace_file_limit();
            let entry_backstop = ts_workspace_entry_backstop(source_cap);
            // Workspace discovery hit the candidate-source cap or the total
            // directory-entry backstop; the file list
            // is partial, so disclose the bound instead of silently analyzing
            // a subset.
            limitations.push(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::DiffScopeOversized,
                    AnalysisStage::LanguageAdapter,
                    AnalysisRecovery::new(
                        AnalysisRecoveryKind::IncreaseConfiguredLimit,
                        crate::analysis_outcome::TYPESCRIPT_DISCOVERY_LIMIT_RECOVERY,
                    )?,
                )
                .with_detail(format!(
                    "Workspace discovery stopped at its limit of {source_cap} TypeScript/JavaScript source files ({TS_MAX_WORKSPACE_FILES_ENV}) or {entry_backstop} directory entries in total before covering the workspace; discovered files are a partial set, so a finding that reports no related test may reflect tests that were never read."
                ))?,
            );
        }
        if workspace_scan.skipped_links > 0 {
            // Symlinks/junctions are not followed during discovery (#4104-D);
            // disclose the count so link-hidden tests or sources are not
            // silently invisible to the analysis.
            let skipped_links = workspace_scan.skipped_links;
            limitations.push(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::LanguageScopeUnsupported,
                    AnalysisStage::LanguageAdapter,
                    AnalysisRecovery::new(
                        AnalysisRecoveryKind::Retry,
                        "Replace symlinked/junctioned paths with real files or directories (discovery does not follow links), then re-run the analysis.",
                    )?,
                )
                .with_affected_items(u64::try_from(skipped_links).unwrap_or(u64::MAX))?
                .with_detail(format!(
                    "typescript_workspace_links_skipped: {skipped_links} symlink/junction entr{} not followed; tests or sources behind them are invisible to this analysis",
                    if skipped_links == 1 { "y was" } else { "ies were" }
                ))?,
            );
        }
        // Post-hoc collision de-dup: identical added lines in the same
        // owner share a content-addressed probe id (path/family/owner/
        // expression, no line number); the ordinal pass keeps them
        // distinct (mirror of the Rust path's `dedup_probe_ids`).
        if workspace_scan.truncated {
            // #11767: a truncated walk cannot back "no test reaches this".
            let source_cap = ts_workspace_file_limit();
            let entry_backstop = ts_workspace_entry_backstop(source_cap);
            for finding in &mut findings {
                crate::analysis::classify::withhold_truncated_discovery_gap(
                    finding,
                    source_cap,
                    entry_backstop,
                    TS_MAX_WORKSPACE_FILES_ENV,
                );
            }
        }
        if !read_limits.is_empty() {
            // #11985: discovered files refused by the byte caps are absent
            // from the test/import index even when the walk completed.
            for finding in &mut findings {
                if crate::analysis::classify::withhold_read_limited_workspace_gap(
                    finding,
                    read_limits.len(),
                    file_read_limit,
                    workspace_read_budget,
                ) {
                    refresh_static_limit_actionability(finding);
                }
            }
        }
        dedup_typescript_probe_ids(&mut findings, &minted_owners);
        limitations.extend(super::unparsed_test_files::limitation_for_unparsed_tests(
            &unparsed_tests,
            &findings,
            |path| source_cache.get(path).map(String::as_str),
        )?);
        if !any_non_evidence_file {
            let kinds = [format!("test: {}", evidence_only_files.len())];
            limitations.extend(crate::analysis::evidence_only::evidence_only_limitation(
                &crate::analysis::evidence_only::EvidenceOnlyWording {
                    language: "TypeScript/JavaScript",
                    every_file_is: "is a test file",
                    files_are: "are test files",
                },
                &evidence_only_files,
                &kinds,
            )?);
        }
        // A project without tests has none to inspect: ask for a first one.
        if all_tests.is_empty()
            && read_limits.is_empty()
            && read_failures.is_empty()
            && parse_limits.is_empty()
            && !workspace_files.iter().any(|file| is_test_file(file))
            && super::first_test::typescript_workspace_admits_no_tests_message(
                workspace_walk_complete,
                excluded_file_patterns,
                source_cache.values().map(String::as_str),
                &options.root,
            )
        {
            super::first_test::ask_for_first_test(
                &mut findings,
                &super::first_test::FirstTestWording {
                    missing_prefix: "No statically linked test call to ",
                    inspect: "inspect existing test calls and their import/export paths; if no suitable test exists, ",
                    no_tests: crate::domain::NO_TYPESCRIPT_TESTS,
                },
            );
        }
        Ok(LanguageDiffResult {
            value_origins: Default::default(),
            findings,
            harness_projections: Vec::new(),
            changed_files: changed_count,
            candidate_line_count: 0,
            changed_files_by_language,
            partial_scope: None,
            skipped_files,
            limitations,
            rust_diagnostic_origins: Default::default(),
            rust_consumed_sources: consumed_sources,
            preview_fact_cache: fact_cache_stats,
            owner_opt_outs: Vec::new(),
        })
    }
}

/// Whether any changed file reaches Phase 2: a TypeScript/JavaScript file the
/// loop below counts (accepted, not generated, not in an excluded directory
/// unless declared hand-written), or a Rust file a Bun bridge profile reads
/// against the TypeScript test index. Mirrors that loop's own skip conditions
/// so the early return cannot hide a file the loop would have analyzed.
fn diff_needs_typescript_workspace(
    changed_files: &[ChangedFile],
    handwritten: &[String],
    excluded_file_patterns: &[String],
) -> bool {
    changed_files.iter().any(|changed| {
        let normalized = normalized_path(&changed.path);
        let bridge_file = BUN_RUST_CROSS_LANGUAGE_BRIDGE_PROFILES
            .iter()
            .any(|profile| normalized == profile.rust_file);
        let excluded =
            typescript_adapter_excludes_path(&changed.path, handwritten, excluded_file_patterns);
        bridge_file || (TypeScriptAdapter.accepts_path(&changed.path) && !excluded)
    })
}

pub(in crate::analysis::language::typescript) fn typescript_adapter_excludes_path(
    path: &Path,
    handwritten: &[String],
    excluded_file_patterns: &[String],
) -> bool {
    is_detectable_generated_typescript_path(path)
        || crate::config::path_matches_preview_excluded_patterns(excluded_file_patterns, path)
        || ((is_detectable_excluded_typescript_path(path)
            || crate::config::is_typescript_non_product_path(path))
            && !crate::config::is_declared_handwritten_typescript_path(handwritten, path))
}

/// Recovery for partial test extraction. Re-running cannot change the
/// result, so the recovery names what the reader can inspect or rewrite.
const TEST_EXTRACTION_PARTIAL_RECOVERY: &str = "Some test files (affected items) register tests in shapes the TypeScript extractor does not index; the JSON limitation detail names samples. Check whether they exercise the changed code before trusting a no-path or weak result, or register them as top-level `test`/`it` calls with plain string titles (array-form `.each` is indexed)";

/// The recovery when every unindexed test comes from a runner ripr does not
/// read: writing the test in another shape would not help (#21703).
const UNMODELLED_RUNNER_RECOVERY: &str = "Some test files (affected items) import `test`/`it` from a module ripr does not read as a test runner; the JSON limitation detail names samples. Check whether they exercise the changed code before trusting a no-path or weak result";

/// Samples named in a multi-file extraction-partial summary.
const TEST_EXTRACTION_PARTIAL_SAMPLES: usize = 3;

/// Collapse per-file test-extraction gaps into one typed limitation. A single
/// gap keeps its path; several gaps carry the file count, the first few
/// samples, and the remainder count.
fn test_extraction_partial_summary(
    gaps: &[TypeScriptTestExtractionGap],
) -> Result<Option<AnalysisLimitation>, String> {
    let recovery = || {
        AnalysisRecovery::new(
            AnalysisRecoveryKind::InspectUnindexedTests,
            if gaps
                .iter()
                .all(|gap| gap.shape == tests_extract::UNMODELLED_RUNNER_IMPORT_SHAPE)
            {
                UNMODELLED_RUNNER_RECOVERY
            } else {
                TEST_EXTRACTION_PARTIAL_RECOVERY
            },
        )
    };
    match gaps {
        [] => Ok(None),
        [gap] => {
            let limitation = test_extraction_partial_limitation(gap);
            Ok(Some(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::LanguageScopeUnsupported,
                    AnalysisStage::LanguageAdapter,
                    recovery()?,
                )
                .with_path(gap.file.to_string_lossy())?
                .with_affected_items(1)?
                .with_detail(format!(
                    "typescript_test_extraction_partial: {} at {}",
                    gap.shape, limitation.sample_source
                ))?,
            ))
        }
        _ => {
            let files = gaps
                .iter()
                .map(|gap| normalized_path(&gap.file))
                .collect::<std::collections::BTreeSet<_>>();
            let samples = gaps
                .iter()
                .take(TEST_EXTRACTION_PARTIAL_SAMPLES)
                .map(|gap| {
                    format!(
                        "{} at {}",
                        gap.shape,
                        test_extraction_partial_limitation(gap).sample_source
                    )
                })
                .collect::<Vec<_>>();
            let remainder = gaps.len().saturating_sub(samples.len());
            let head = format!(
                "typescript_test_extraction_partial: {} test file(s) register tests the extractor does not index",
                files.len()
            );
            let mut detail = format!("{head}; e.g. {}", samples.join("; "));
            if remainder > 0 {
                detail.push_str(&format!(" (+{remainder} more)"));
            }
            if detail.chars().count()
                > crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS
            {
                detail = head;
            }
            Ok(Some(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::LanguageScopeUnsupported,
                    AnalysisStage::LanguageAdapter,
                    recovery()?,
                )
                .with_affected_items(u64::try_from(files.len()).unwrap_or(u64::MAX))?
                .with_detail(detail)?,
            ))
        }
    }
}

/// Components named in a multi-component summary.
const UNREAD_COMPONENT_SAMPLES: usize = 3;

/// One typed limitation for the component files that stand between a test and
/// a changed owner (#20700), each with the number of findings it covers.
fn unread_component_limitation(
    components: &std::collections::BTreeMap<PathBuf, u64>,
) -> Result<Option<AnalysisLimitation>, String> {
    if components.is_empty() {
        return Ok(None);
    }
    let findings: u64 = components.values().sum();
    let limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::VerifySeparately,
            "ripr does not read component files. Check by hand whether the tests that load the named component assert what this change affects.",
        )?,
    )
    .with_affected_items(findings)?;
    let names: Vec<String> = components
        .keys()
        .map(|file| normalized_path(file))
        .collect();
    let [only] = names.as_slice() else {
        let shown = names.len().min(UNREAD_COMPONENT_SAMPLES);
        let more = match names.len() - shown {
            0 => String::new(),
            more => format!(" (+{more} more)"),
        };
        let head = format!(
            "typescript_unread_component_route: tests load {} component files that reach the changed code, and ripr does not read them",
            names.len()
        );
        let detail = format!("{head}: {}{more}", names[..shown].join(", "));
        let fits =
            detail.chars().count() <= crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS;
        return limitation
            .with_detail(if fits { detail } else { head })
            .map(Some);
    };
    limitation
        .with_path(only)?
        .with_detail(
            "typescript_unread_component_route: a test loads this component, which reaches the changed code, and ripr does not read it",
        )
        .map(Some)
}

/// Recovery for conditional assertion credit. Static analysis cannot decide
/// the branch condition, so the reader resolves the caveat with runtime
/// coverage, not a re-run.
const CONDITIONAL_ASSERTION_CREDIT_RECOVERY: &str = "Static analysis cannot evaluate the branch condition; runtime coverage establishes whether the check executes.";

/// Samples named in a multi-file conditional-credit summary.
const CONDITIONAL_ASSERTION_CREDIT_SAMPLES: usize = 3;

/// Collapse per-file conditional-credit gaps into one typed limitation,
/// mirroring `test_extraction_partial_summary`: a single gap keeps its path;
/// several gaps carry the file count, the first few samples and the
/// remainder count. The credited oracle is unchanged — this only discloses
/// that the branch holding it may never execute (#8714). Callers pass only
/// diff-scoped gaps (`diff_scoped_credit_gaps`).
fn conditional_assertion_credit_summary(
    gaps: &[&TypeScriptConditionalCreditGap],
) -> Result<Option<AnalysisLimitation>, String> {
    conditional_gap_summary(gaps, ConditionalGapKind::AssertionCredit)
}

/// Which unevaluated-condition disclosure a gap summary is for.
#[derive(Clone, Copy)]
enum ConditionalGapKind {
    /// An assertion sits under the condition and keeps its credit (#8714).
    AssertionCredit,
    /// A test registration sits under the condition and earns no credit
    /// (#10438).
    Registration,
    /// An assertion sits under an environment condition or an empty loop and
    /// earns no credit (#17987).
    AssertionWithheld,
}

impl ConditionalGapKind {
    fn name(self) -> &'static str {
        match self {
            Self::AssertionCredit => "typescript_conditional_assertion_credit",
            Self::Registration => "typescript_conditional_registration",
            Self::AssertionWithheld => "typescript_conditional_assertion_withheld",
        }
    }

    fn plural_subject(self) -> &'static str {
        match self {
            Self::AssertionCredit => {
                "credit assertions under conditions static analysis cannot evaluate"
            }
            Self::Registration => "register tests under conditions static analysis cannot evaluate",
            Self::AssertionWithheld => {
                "hold assertions under an environment condition or an empty loop, which earn no credit"
            }
        }
    }

    fn limitation(self, gap: &TypeScriptConditionalCreditGap) -> TypeScriptNamedLimitation {
        match self {
            Self::AssertionCredit => conditional_assertion_credit_limitation(gap),
            Self::Registration => conditional_registration_limitation(gap),
            Self::AssertionWithheld => conditional_assertion_withheld_limitation(gap),
        }
    }
}

/// The most characters of a condition a limitation detail quotes. Each `if` is
/// cut on its own, but a test under many nested ones joins them all (#22854).
const SHOWN_CONDITION_CHARS: usize = 320;

/// `condition`, or its start and `...` when it is longer than the bound, so the
/// place that follows it in the detail is kept.
fn shown_condition(condition: &str) -> std::borrow::Cow<'_, str> {
    match condition.char_indices().nth(SHOWN_CONDITION_CHARS) {
        Some((end, _)) => format!("{}...", condition[..end].trim_end()).into(),
        None => condition.into(),
    }
}

fn conditional_gap_summary(
    gaps: &[&TypeScriptConditionalCreditGap],
    kind: ConditionalGapKind,
) -> Result<Option<AnalysisLimitation>, String> {
    let recovery = || {
        AnalysisRecovery::new(
            AnalysisRecoveryKind::VerifySeparately,
            CONDITIONAL_ASSERTION_CREDIT_RECOVERY,
        )
    };
    match gaps {
        [] => Ok(None),
        [gap] => {
            let gap = *gap;
            let limitation = kind.limitation(gap);
            Ok(Some(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::UnevaluatedCondition,
                    AnalysisStage::LanguageAdapter,
                    recovery()?,
                )
                .with_path(gap.file.to_string_lossy())?
                .with_affected_items(1)?
                .with_detail(format!(
                    "{}: `{}` at {}",
                    kind.name(),
                    shown_condition(&gap.condition),
                    limitation.sample_source
                ))?,
            ))
        }
        _ => {
            let files = gaps
                .iter()
                .map(|gap| normalized_path(&gap.file))
                .collect::<std::collections::BTreeSet<_>>();
            let samples = gaps
                .iter()
                .take(CONDITIONAL_ASSERTION_CREDIT_SAMPLES)
                .map(|gap| {
                    format!(
                        "`{}` at {}",
                        gap.condition,
                        kind.limitation(gap).sample_source
                    )
                })
                .collect::<Vec<_>>();
            let remainder = gaps.len().saturating_sub(samples.len());
            let head = format!(
                "{}: {} test file(s) {}",
                kind.name(),
                files.len(),
                kind.plural_subject()
            );
            let mut detail = format!("{head}; e.g. {}", samples.join("; "));
            if remainder > 0 {
                detail.push_str(&format!(" (+{remainder} more)"));
            }
            if detail.chars().count()
                > crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS
            {
                detail = head;
            }
            Ok(Some(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::UnevaluatedCondition,
                    AnalysisStage::LanguageAdapter,
                    recovery()?,
                )
                .with_affected_items(u64::try_from(files.len()).unwrap_or(u64::MAX))?
                .with_detail(detail)?,
            ))
        }
    }
}

/// Conditional-credit gaps scoped to the test files a set of findings
/// actually credited (review on #8714): the credit consumption happens in
/// the test file holding the related test, which the diff usually does not
/// touch; a gap in a test file no finding relates to must not mark this
/// analysis partial. Normalization matches the related-test path
/// convention so separator spelling cannot split a match.
/// Narrow file-scoped credit gaps to the tests the findings consulted
/// (RIPR-SPEC-0243 rule 11). A conditional assertion sits inside one test's
/// registration call; it cannot hide the oracle of a different test that
/// the findings consulted in the same file, so a site enclosed only by
/// other registered tests is dropped. Fail-closed: a site no registered
/// test encloses (a hook, a helper, a describe-level branch), a gap without
/// recorded sites, and any file whose tests come from an expanded suite
/// factory (reported lines are not the walked source's) keep the whole
/// file's disclosure.
fn credit_gaps_in_consulted_tests(
    gaps: &[&TypeScriptConditionalCreditGap],
    all_tests: &[TypeScriptTest],
    consulted_test_lines: &std::collections::BTreeSet<(String, usize)>,
) -> Vec<TypeScriptConditionalCreditGap> {
    gaps.iter()
        .filter_map(|gap| {
            let file = normalized_path(&gap.file);
            let file_tests: Vec<&TypeScriptTest> = all_tests
                .iter()
                .filter(|test| normalized_path(&test.file) == file)
                .collect();
            if gap.sites.is_empty()
                || file_tests
                    .iter()
                    .any(|test| test.factory_call_line.is_some())
            {
                return Some((*gap).clone());
            }
            let test_lines: std::collections::BTreeSet<usize> =
                file_tests.iter().map(|test| test.line).collect();
            let relevant: Vec<TypeScriptCreditSite> = gap
                .sites
                .iter()
                .filter(|site| {
                    let mut enclosing = site
                        .enclosing_call_lines
                        .iter()
                        .filter(|line| test_lines.contains(line))
                        .peekable();
                    enclosing.peek().is_none()
                        || enclosing
                            .any(|line| consulted_test_lines.contains(&(file.clone(), *line)))
                })
                .cloned()
                .collect();
            let first = relevant.first()?;
            Some(TypeScriptConditionalCreditGap {
                file: gap.file.clone(),
                sample_line: first.line,
                condition: first.condition.clone(),
                sites: relevant,
            })
        })
        .collect()
}

fn consulted_credit_gaps<'a>(
    gaps: &'a [TypeScriptConditionalCreditGap],
    consulted_test_files: &std::collections::BTreeSet<String>,
) -> Vec<&'a TypeScriptConditionalCreditGap> {
    gaps.iter()
        .filter(|gap| consulted_test_files.contains(&normalized_path(&gap.file)))
        .collect()
}

/// A whole decimal on a continuation line, optionally terminated as a
/// declaration or parameter. A larger changed expression keeps its own text.
fn standalone_decimal(text: &str) -> Option<&str> {
    let text = text.trim();
    let value = text.strip_suffix([';', ',']).unwrap_or(text).trim_end();
    (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())).then_some(value)
}
