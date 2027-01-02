//! Python preview adapter.
//!
//! See `docs/specs/RIPR-SPEC-0028-python-preview-static-facts.md` and
//! `docs/adr/0009-python-parser-substrate.md`.
//!
//! This slice extracts the first useful syntax-first Python facts:
//!
//! - owners for module functions, async functions, class methods, and
//!   `@staticmethod` / `@classmethod` methods;
//! - pytest `test_*` functions, parametrized pytest tests, and
//!   `unittest.TestCase.test_*` methods;
//! - pytest, unittest, and mock assertion/oracle facts;
//! - related-test references by direct calls, import-alias calls, and
//!   conservative same-stem proximity.
//!
//! Import-graph matching, static limits, editor routing, generated tests,
//! runtime execution, and provider calls remain out of scope.
//! Strong exact-value assertions can produce `exposed`; weaker or unknown
//! related-test oracles produce `weakly_exposed`; missing related tests produce
//! `no_static_path`.

use super::super::{AnalysisOptions, diff::ChangedFile, fingerprint_probe_id};
use super::read_limit_disclosure::bounded_read_limit_limitations;
use super::{
    LanguageAdapter, LanguageDiffResult, LanguageId, LanguageRepoResult, PreviewFactCacheStats,
    route,
};
mod added_condition;
mod admission;
mod annotation_reads;
#[cfg(test)]
mod assertion_helper_tests;
mod assertion_selection;
mod asv_benchmarks;
mod blueprint_prefix;
mod bounded_read;
mod dead_code;
mod dead_local_store;
mod example_files;
mod except_clause;
mod fact_serde;
mod fact_store;
mod shared_list;
pub(crate) use fact_store::PythonFileFactStore;
mod multiline_separator;
mod teardown;
mod workspace_reach;
mod wrapped_statement;
use crate::analysis::committed_source::exists_at;
use crate::analysis::workspace::{
    changed_source_files_absent_from_worktree, limitations_for_absent_changed_files,
};
use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};
use crate::config::{
    OraclePolicy, is_detectable_excluded_python_path, is_detectable_generated_python_path,
};
#[cfg(test)]
use crate::domain::{
    DeltaKind, FlowSinkKind, LanguageId as DomainLanguageId, LanguageStatus, RelatedTest,
    StageState,
};
use crate::domain::{
    ExposureClass, Finding, MissingDiscriminatorFact, OracleKind, OracleStrength, OwnerKind,
    ProbeFamily, StaticLimitKind, StopReason, SymbolId,
};
use bounded_read::{
    PYTHON_MAX_WORKSPACE_FILES_ENV, PythonDiffWalkLimits, WorkspaceFileSelection,
    read_diff_sources_capped,
};
use multiline_separator::LiteralEdit;
use rayon::prelude::*;
use rustpython_parser::ast::Expr;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
    path::{Path, PathBuf},
};

/// Mark unavailable lexical context. This exact text is not an established stable
/// equivalence; consumers still need to refuse identity-based reuse for v1u.
fn normalize_python_expression(expression: &str) -> String {
    format!("\0python-uncertain-v1\0{expression}")
}

#[derive(Clone, Copy)]
struct LiteralFlags {
    has_whitespace: bool,
    triple_quoted: bool,
    /// First possible brace, or the token end for an f-string without braces.
    /// Cache it once, even for many changed rows in one token.
    formatted_prefix_end: Option<usize>,
}

/// Lex a whole file once so fragment boundaries are not mistaken for string
/// boundaries. None means the caller lacks trustworthy source context.
struct PythonIdentityContext<'a> {
    source: &'a str,
    lines: Vec<(usize, usize)>,
    literals: Vec<(usize, usize, LiteralFlags)>,
    comment_ends: Vec<usize>,
}

impl<'a> PythonIdentityContext<'a> {
    fn new(source: &'a str) -> Option<Self> {
        use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
        let mut literals = Vec::new();
        for token in lex(source, Mode::Module) {
            if let (
                Tok::String {
                    kind,
                    triple_quoted,
                    ..
                },
                range,
            ) = token.ok()?
            {
                let (start, end) = (usize::from(range.start()), usize::from(range.end()));
                let text = source.get(start..end)?;
                literals.push((
                    start,
                    end,
                    LiteralFlags {
                        has_whitespace: text.chars().any(char::is_whitespace),
                        triple_quoted,
                        formatted_prefix_end: kind
                            .is_any_fstring()
                            .then(|| text.find(['{', '}']).map_or(end, |at| start + at)),
                    },
                ));
            }
        }
        // The installed lexer skips comments. Walk bytes outside its verified
        // string token spans, consuming each comment through its physical line
        // ending. Quotes or # characters inside comments cannot open a string.
        let bytes = source.as_bytes();
        let (mut pos, mut literal_index) = (0, 0);
        let mut comment_ends = Vec::new();
        while pos < bytes.len() {
            while literals
                .get(literal_index)
                .is_some_and(|(_, end, _)| *end <= pos)
            {
                literal_index += 1;
            }
            if let Some((start, end, _)) = literals.get(literal_index)
                && *start <= pos
                && pos < *end
            {
                pos = *end;
                continue;
            }
            if bytes[pos] == b'#' {
                while pos < bytes.len() && !matches!(bytes[pos], b'\r' | b'\n') {
                    pos += 1;
                }
                if pos < bytes.len() {
                    comment_ends.push(pos);
                }
            } else {
                pos += 1;
            }
        }
        let mut lines = Vec::new();
        let mut start = 0;
        for segment in source.split_inclusive('\n') {
            let line = segment.strip_suffix('\n').unwrap_or(segment);
            let line = line.strip_suffix('\r').unwrap_or(line);
            lines.push((start, start + line.len()));
            start += segment.len();
        }
        Some(Self {
            source,
            lines,
            literals,
            comment_ends,
        })
    }

    fn literal_at(&self, offset: usize) -> Option<&(usize, usize, LiteralFlags)> {
        let index = self
            .literals
            .partition_point(|&(_, stop, _)| stop <= offset);
        self.literals
            .get(index)
            .filter(|&&(open, _, _)| open <= offset)
    }

    fn normalize_line(&self, line: usize, expected: &str) -> Option<String> {
        let &(start, end) = self.lines.get(line.checked_sub(1)?)?;
        if self.source.get(start..end)? != expected {
            return None;
        }
        self.normalize(line, expected)
    }

    fn normalize(&self, line: usize, expected: &str) -> Option<String> {
        let &(line_start, line_end) = self.lines.get(line.checked_sub(1)?)?;
        let source_line = self.source.get(line_start..line_end)?;
        // Diff lines include their indentation; repo facts contain the exact
        // (possibly multiline) AST source span without leading indentation.
        if source_line == expected {
            return self.normalize_span(line_start, expected);
        }
        let first = expected.split('\n').next()?;
        let first = first.strip_suffix('\r').unwrap_or(first);
        if first.is_empty() {
            return None;
        }
        // The same statement text may repeat on one physical line
        // (`return x; return x`). That is ambiguous only when the occurrences
        // normalize differently; identical readings are one identity.
        let mut result: Option<String> = None;
        for (offset, _) in source_line.match_indices(first) {
            let Some(candidate) = self.normalize_span(line_start + offset, expected) else {
                continue;
            };
            match &result {
                Some(previous) if *previous != candidate => return None,
                _ => result = Some(candidate),
            }
        }
        result
    }

    fn normalize_span(&self, start: usize, expected: &str) -> Option<String> {
        let end = start.checked_add(expected.len())?;
        let text = self.source.get(start..end)?;
        if text != expected {
            return None;
        }
        let mut result = String::with_capacity(text.len());
        let mut pending_space = false;
        let mut versioned = false;
        let mut after_comment = false;
        let mut skip_lf_at = None;
        let mut comment_index = self.comment_ends.partition_point(|end| *end < start);
        let mut index = self
            .literals
            .partition_point(|(_, close, _)| *close <= start);
        for (relative, ch) in text.char_indices() {
            let offset = start + relative;
            if skip_lf_at == Some(offset) && ch == '\n' {
                skip_lf_at = None;
                continue;
            }
            if self.comment_ends.get(comment_index) == Some(&offset) {
                pending_space = false;
                result.push('\n');
                versioned = true;
                after_comment = true;
                if ch == '\r' && self.source.as_bytes().get(offset + 1) == Some(&b'\n') {
                    skip_lf_at = Some(offset + 1);
                }
                comment_index += 1;
                continue;
            }
            while self
                .literals
                .get(index)
                .is_some_and(|(_, close, _)| *close <= offset)
            {
                index += 1;
            }
            let inside = self
                .literals
                .get(index)
                .is_some_and(|(open, close, _)| *open <= offset && offset < *close);
            if inside {
                versioned |= self.literals[index].2.has_whitespace;
            }
            if ch.is_whitespace() && !inside {
                if !after_comment {
                    pending_space |= !result.is_empty();
                }
            } else {
                after_comment = false;
                if pending_space {
                    result.push(' ');
                    pending_space = false;
                }
                result.push(ch);
            }
        }
        if versioned {
            Some(format!("\0python-literal-v1\0{result}"))
        } else {
            Some(result)
        }
    }
}

/// Rebind a just-classified probe using source-verified lexical boundaries.
/// The caller rebinds its value-origin receipt after any subsequent ordinal.
fn reidentify_python_finding(finding: &mut Finding, normalized: &str) {
    // The Python path can contain colons on Unix. Split the fixed prefix
    // from the left and family/fingerprint from the right.
    let Some((prefix, remainder)) = finding.probe.id.0.split_once(':') else {
        return;
    };
    let Some((path_and_family, _fingerprint)) = remainder.rsplit_once(':') else {
        return;
    };
    let Some((path, family)) = path_and_family.rsplit_once(':') else {
        return;
    };
    let mut id = fingerprint_probe_id(
        prefix,
        path,
        family,
        finding
            .probe
            .owner
            .as_ref()
            .map_or("", |owner| owner.0.as_str()),
        normalized,
        1,
    );
    let marker = if normalized.starts_with("\0python-literal-v1\0") {
        Some("v1-")
    } else if normalized.starts_with("\0python-uncertain-v1\0") {
        Some("v1u-")
    } else {
        None
    };
    if let (Some(marker), Some(separator)) = (marker, id.0.rfind(':')) {
        id.0.insert_str(separator + 1, marker);
    }
    finding.id = id.0.clone();
    finding.probe.id = id;
}

#[cfg(test)]
#[path = "python/python_identity_review_controls_tests.rs"]
mod python_identity_review_controls;

/// Workspace files whose facts are extracted per parallel batch before the
/// batch is folded, bounding how many unfolded fact sets are alive at once.
const FACT_EXTRACTION_BATCH_FILES: usize = 256;

// New modules: declare a helper as a child of the module that uses it
// (`mod patch_scope;` in `bool_oracle.rs`, file `bool_oracle/patch_scope.rs`)
// and a module's unit tests as its own `#[cfg(test)] mod tests;`. Insertions
// here from independent PRs keep landing in the same alphabetical gap and the
// merge queue ejects one of them (#19099). Add a line here only for a module
// several siblings import through this file.
mod approx_band;
mod approx_behind_name;
mod arm_activation;
mod attribute_store;
mod body_guard;
mod bool_oracle;
mod boundary;
mod call_chain;
mod call_failure;
mod caller_reach;
mod caller_rows;
mod caplog_text;
mod cast_only;
mod chosen_return_lists;
mod class_attr_pin;
mod class_attr_reader;
mod class_field_default;
mod classify;
mod coarse_projection;
mod computed_argument;
mod conditional_defs;
mod conditional_expression;
mod conditional_methods;
mod constructor_store;
mod dataclass_default;
mod deleted_lines;
mod derived_expectation;
mod direct_none;
mod django_routes;
#[cfg(test)]
mod django_routes_tests;
mod doctest_eval;
mod doctest_tests;
mod forwarder_rows;
pub(crate) use doctest_tests::PythonDoctestInputs;
mod distinct_text;
mod dunder_truthiness;
mod guard_activation;
mod guard_atoms;
mod guard_credit;
mod handler_entry;

mod handed_object;

mod header_annotations;
mod helper_inline;
mod import_adds_binding;
mod import_identity;
#[cfg(test)]
mod import_identity_tests;
mod imported_call_operator;
mod imported_mixins;
mod integer_expression;
mod known_equality_helpers;
mod later_raise;
mod library_decorators;
mod line_index;
mod local_receivers;
mod loop_entry;
mod loop_walk;
mod match_alternatives;
mod math_infinity;
// The may-reach graph is built and measured by tests and the corpus report
// only; no verdict reads it yet (#11425), so it is not part of the shipped
// build.
mod class_constant;
#[cfg(test)]
mod may_reach;
mod membership_activation;
mod membership_constant;
mod message_call;
mod message_pin;
mod module_entry;
mod module_namesake;
mod module_value;
mod overload_stub;
mod private_rename;
mod range_activation;
mod returned_function;
mod test_local_literal;
mod type_checking_block;
mod type_guard;
mod typing_marker_reexport;
mod uncredited_bool_boundary;
mod unevaluated_expression;
mod verify_interpreter;
mod version_run;
mod weaker_checks;
mod wrapped_call;
use classify::{PythonNoBehaviorContext, classify_change_with_value_origins};
#[cfg(test)]
use classify::{
    classify_change, classify_change_with_context, classify_change_with_old,
    classify_change_with_source,
};
mod bound_receiver_guard;
mod built_object_member;
mod call_variant;
mod closure_argument;
mod compound_atom_boundary;
mod connective_swap;
mod constant_arithmetic;
mod constructor_raise;
mod decimal_integer_budget;
mod default_equal_keyword;
mod discriminators;
mod effect_alignment;
#[cfg(test)]
mod effect_order_tests;
mod environment_default;
#[cfg(test)]
mod exception_body_call_tests;
mod exception_variant;
#[cfg(test)]
mod exception_variant_tests;
mod export_list;
mod file_class_ancestry;
mod forwarded_param;
mod generated_machine;
mod hypothesis;
#[cfg(test)]
mod imported_raise_class_tests;
mod method_default;
mod method_result_local;
mod mixin_run_hooks;
mod module_constants;
mod module_parse;
mod nested_result;
mod new_error_test;
mod new_function_test;
mod no_behavior;
mod one_line_body;
mod operand_activation;
mod oracles;
mod other_uses;
mod owner_exact;
mod owner_method_result;
mod owner_reentry;
mod owner_result_field;
mod owner_substitution;
#[cfg(test)]
mod owners_import_sharing_tests;
mod owners_tests;
mod package_aliases;
mod param_fixtures;
mod parametrize;
mod parametrized_singleton_identity;
mod parse_budget;
mod plain_case_bases;
mod positional_only_marker;
mod print_readers;
mod probe_shape;
mod project_case_bases;
mod property_read;
mod raised_local;
mod raised_message;
mod raised_response;
mod reexports;
mod reindented_lines;
mod related_tests;
mod replaced_checks;
mod repo;
mod result_other_member;
mod returned_dict_local;
mod route_apps;
mod route_client;
mod row_discriminator_coverage;
#[cfg(test)]
mod row_discriminator_coverage_tests;
mod row_miss;
mod row_reach;
mod rustpython_substrate;
mod self_container_reader;
#[cfg(test)]
mod self_container_reader_tests;
mod setup_receivers;
mod sink_alignment;
mod sole_element;
mod source_facts;
mod table_readers;
mod table_reads;
mod table_rows;
mod uncredited_membership;
mod value_helpers;
#[cfg(test)]
use discriminators::{
    first_python_keyword_argument, is_literal_python_model_field_value,
    is_python_constructor_callee, is_simple_python_model_field_value,
    python_boundary_discriminator, python_keyword_argument_parts,
    python_output_or_call_discriminator, python_return_constructor_field_parts,
    python_return_dict_field_parts, python_route_response_field_discriminator,
    split_python_constructor_call, top_level_equals,
};
use discriminators::{
    first_python_string_literal, is_python_control_predicate_line, parse_attribute_assignment,
    python_assignment_constructor_field_parts, python_dict_field_segment_parts,
    python_exit_code_discriminator, python_return_constructor_field_discriminator,
    python_return_dict_field_discriminator, python_string_literal_value, split_python_assignment,
    top_level_python_segments,
};
pub(crate) use no_behavior::def_line_has_parameter_default;
use no_behavior::{
    BracketEvidence, header_param_line_defaults, is_annotation_only_header_line_change,
    is_python_import_line, is_python_structural_line, is_structural_def_header_text,
    line_is_direct_header_parameter, multi_line_def_header_span, python_quiet_lines_covered_by_run,
};
#[cfg(test)]
use no_behavior::{
    analyze_call_args, changed_default_value_params, free_function_call_arglists,
    is_annotation_only_def_change, is_annotation_only_var_change, is_python_no_behavior_line,
};
use oracles::collect_assertions_from_statements;
#[cfg(test)]
use probe_shape::{
    canonical_python_gap_for, classify_probe_shape, classify_probe_shape_with_old,
    contains_mock_initializer, looks_like_call_expression,
};
#[cfg(test)]
use related_tests::{
    PythonRelatedCandidate, PythonRelationKind, binding_target_for_construction, body_calls_owner,
    construct_result_is_called, contains_any_attribute_call, find_related_tests,
    has_unclosed_quote, imported_module_matches_owner, local_binding_calls_owner,
    normalize_similarity_key, normalize_test_stem, owner_similarity_keys,
    python_repair_placement_on, related_test_candidates, related_test_relation, same_stem_related,
    similarity_key_contains, verify_command_for_test_on,
};
use related_tests::{
    assertion_calls_method_only_on_foreign_receiver, first_parenthesized_string_argument,
    import_source_module_matches_owner, strong_test_calls_owner_method_on_bound_receiver,
    strong_test_imports_owner_from_module, strong_tests_import_only_rival_modules,
};
#[cfg(test)]
use sink_alignment::strong_oracle_observes_owner;
#[cfg(test)]
use sink_alignment::{
    classify_sink_alignment, dict_changed_keys_and_values, fstring_change_is_length_invariant,
    fstring_template, oracle_is_pure_len_aggregate, oracle_text_observes_token,
    parse_dict_literal_fields,
};
#[cfg(test)]
use source_facts::parse_module;
pub(crate) use source_facts::{detect_python_test_framework, detect_python_test_frameworks};
use source_facts::{
    extract_source_facts, extract_workspace_source_facts, source_fact_snapshot_observation,
};
pub(crate) use verify_interpreter::src_layout_import_unestablished;
mod source_utils;
mod suppress_binding;
/// The adapter's test-file authority, for partial-diff ordering (#17396).
pub(in crate::analysis::language) use source_utils::is_test_file as is_python_test_file;
use source_utils::{is_test_file, normalized_path};
mod callee_patch;
mod collection_config;
mod collection_item_filter;
mod collection_item_keywords;
mod decorator_guidance;
mod fixture_substitution;
mod fixtures;
mod forwarding_decorator;
mod getattr_builtin_gate;
mod helper_assertions;
mod literal_patch;
mod module_callees;
mod receiver_attribute_calls;
mod result_unread_store;
mod run_again_memo;
#[cfg(test)]
mod run_again_memo_tests;
mod same_class_callees;
mod static_limits;
mod str_affix_guard;
mod stream_write;
mod string_transform;
mod swallowed_code;
mod template_registration;
mod term_activation;
mod test_activation;
mod truthiness_swap;
mod unpassed_keyword;
mod unrelated_patch;
use static_limits::{
    PrefixScan, PythonStaticLimit, has_identifier_boundary, line_prefix_before,
    python_callee_start_has_boundary, python_prefix_hides_code,
};
mod cli_runner;
mod cli_subcommand;
mod transitive_reach;
#[cfg(test)]
use static_limits::{
    contains_dynamic_dispatch, contains_dynamic_import, contains_metaprogramming,
    is_known_mock_constructor_import, is_transparent_owner_decorator,
    is_transparent_owner_decorator_for_owner, line_uses_imported_symbol, static_limit_for_change,
    test_has_mocked_module,
};

mod workspace;
use crate::analysis::diff::reconstruct_old_source;
#[cfg(test)]
use workspace::collect_workspace_python_files_with_handwritten;
use workspace::{line_is_in_ranges, owner_for_changed_line, visit_workspace_with_handwritten};

/// Python preview adapter.
///
/// Stateless: routing, parsing, and per-file extraction only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PythonAdapter;

/// Normalize extracted assertions against the same owners and source bytes in both
/// Python producers. A helper can compare a result to itself, so check derived
/// expectations after recognizing library equality and boolean calls.
fn credit_extracted_oracles<'a, 'b, 'o>(
    root: &Path,
    tests: &mut [PythonTest],
    owners: impl IntoIterator<Item = &'o PythonOwner, IntoIter: Clone>,
    read_source: impl Fn(&Path) -> Option<&'a str> + Sync,
    stored_bindings: impl Fn(&Path) -> Option<&'b derived_expectation::FileBindings> + Sync,
) {
    let owners = owners.into_iter();
    bool_oracle::credit_bare_bool_asserts(tests, owners.clone(), &read_source);
    known_equality_helpers::credit_known_equality_helpers(
        tests,
        &read_source,
        known_equality_helpers::workspace_libraries(root),
    );
    derived_expectation::demote_derived_expectations(tests, owners, read_source, stored_bindings);
}

/// Publish one production Python finding after the shared witness retain hook
/// (#4790 / #6426 parity with the Rust adapter).
pub(in crate::analysis::language::python) fn publish_production_finding(
    findings: &mut Vec<Finding>,
    finding: Finding,
) {
    crate::analysis::witness::retain_finding_projection(&finding);
    findings.push(finding);
}

/// Record which related rows live in a test file the diff changed (#14027) so
/// the one shared headline pick can prefer them. Nothing is stamped when the
/// ranked anchor already is in a changed file or no eligible anchor exists.
/// Display evidence only: row order, class and oracle strength are untouched.
///
/// A doctest prompt's row names the file holding the prompt, which for a
/// docstring is the changed owner module itself. That file being in the diff
/// says nothing about the example, so `doctest_prompts` rows never count as
/// changed tests (#18140).
fn stamp_related_tests_changed_in_diff(
    finding: &mut Finding,
    changed_files: &BTreeSet<PathBuf>,
    doctest_prompts: &BTreeSet<(PathBuf, usize)>,
) {
    let changed = |file: &PathBuf, line: usize| {
        changed_files.contains(file) && !doctest_prompts.contains(&(file.clone(), line))
    };
    // The headline anchors on the ranked headline row (#14483 observation
    // tier first), not on row 0, so the skip asks whether that anchor is
    // already in a changed file. Reading row 0 here let a changed, non-observing row 0
    // suppress the marks a later changed row needed to displace an untouched
    // anchor (#14083 B5a).
    if changed_files.is_empty()
        || finding
            .headline_related_test()
            .is_none_or(|anchor| changed(&anchor.file, anchor.line))
    {
        return;
    }
    finding.evidence.extend(
        finding
            .related_tests
            .iter()
            .filter(|row| changed(&row.file, row.line))
            .map(|row| {
                format!(
                    "{}{}:{}",
                    crate::domain::RELATED_TEST_CHANGED_IN_DIFF_PREFIX,
                    normalized_path(&row.file),
                    row.line
                )
            }),
    );
}

/// Whether `text` holds `name` as a whole Python identifier.
fn mentions_python_name(text: &str, name: &str) -> bool {
    let is_ident = |byte: u8| (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_';
    !name.is_empty()
        && text.match_indices(name).any(|(start, _)| {
            let end = start + name.len();
            (start == 0 || !is_ident(text.as_bytes()[start - 1]))
                && !text.as_bytes().get(end).is_some_and(|byte| is_ident(*byte))
        })
}

/// Whether `line` is a decorator in a run of added decorator lines that ends
/// at an added `def` or `class` line: the decorators of a newly added
/// definition. A decorator added above an existing definition, or beside
/// unrelated added lines, is an edit of that definition and keeps its probe.
fn opens_added_definition(
    added_lines: &[crate::analysis::diff::ChangedLine],
    line: &crate::analysis::diff::ChangedLine,
) -> bool {
    let is_decorator = |text: &str| {
        text.trim_start()
            .strip_prefix('@')
            .and_then(|rest| rest.chars().next())
            .is_some_and(|ch| ch == '_' || ch.is_alphabetic())
    };
    if !is_decorator(&line.text) {
        return false;
    }
    let mut next = line.line;
    loop {
        next += 1;
        let Some(following) = added_lines.iter().find(|added| added.line == next) else {
            return false;
        };
        let text = following.text.trim_start();
        if is_decorator(text) {
            continue;
        }
        return text.starts_with("def ")
            || text.starts_with("async def ")
            || text.starts_with("class ");
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct PythonOwner {
    name: String,
    qualified_name: String,
    file: PathBuf,
    start_line: usize,
    end_line: usize,
    owner_kind: Option<OwnerKind>,
    decorators: Vec<String>,
    imports: shared_list::SharedList<PythonImport>,
    cli_receiver_names: Vec<String>,
    route_paths: Vec<String>,
    /// Lowercase HTTP verbs each `route_paths` entry accepts, index-aligned;
    /// an empty entry means the verb is not statically known.
    route_methods: Vec<Vec<String>>,
    /// Receiver of each route decorator (`app` in `@app.get`), index-aligned
    /// with `route_paths`.
    route_receivers: Vec<String>,
    dynamic_route_decorators: Vec<String>,
    /// Decorator names whose binding is not the plain name they spell: a
    /// decorator written as a call (`@final(wrapper)`) or one whose first
    /// segment is redefined at module level. Transparent-decorator rules must
    /// not trust the import for these.
    unplain_decorators: Vec<String>,
    /// First and last source line of a function owner's decorator list. The
    /// `def` line starts the owner, so a changed decorator argument
    /// (`@retry(3)`) would otherwise fall to the module owner and never see
    /// the owner's decorator-indirection limit. `None` without decorators and
    /// for class and module owners.
    decorator_lines: Option<(usize, usize)>,
    /// Declared parameters of a function/method owner, in declaration order.
    /// Empty for class and module owners. Used only to bind literal test-call
    /// arguments to predicate boundary operands (`boundary.rs`).
    parameters: Vec<PythonParameter>,
    /// Dotted paths of the packages (through `__init__.py`) and of the modules
    /// (through an explicit import) that re-export this owner under its own name (`reexports.rs`). Empty until the workspace pass fills it.
    reexport_modules: Vec<String>,
    /// For a method owner whose class is defined at module top level: the same
    /// for that class (`reexports.rs`). With the owner's own module paths these are the
    /// only modules a `from M import Class` may name and still mean the
    /// owner's class. Empty for other owners and until the workspace pass
    /// fills it.
    #[serde(default)]
    class_reexport_modules: Vec<String>,
    /// Those of `reexport_modules` and `class_reexport_modules` that are plain
    /// modules (`app/http.py`), which `from app import http` binds. Empty until
    /// the workspace pass fills it.
    #[serde(default)]
    importing_modules: Vec<String>,
    /// Whether a `from <owner module> import *` binds this owner: the name is
    /// public and the module's `__all__` is absent or lists it. `false` until
    /// the workspace pass fills it, and when the module source is unavailable
    /// or its `__all__` is unresolved (`reexports.rs`).
    star_exported: bool,
    /// Src-layout short module names of this owner's file that another
    /// workspace source file also produces (`related_tests.rs`, #4566).
    /// Empty until the workspace pass fills it.
    ambiguous_src_modules: Vec<related_tests::AmbiguousSrcModule>,
    /// Test-local modules that shadow a top-level name of this owner's module
    /// paths for tests under pytest's prepend import mode (`related_tests.rs`,
    /// #13706). Empty until the workspace pass fills it.
    #[serde(default)]
    test_local_shadows: Vec<related_tests::TestLocalShadow>,
    /// Dotted module paths of other workspace source files that define a
    /// free function with this owner's name (`related_tests.rs`, #8759). A
    /// test that imports the name from one of them (and from no module that
    /// may be this owner's) exercises that definition instead. Empty until
    /// the workspace pass fills it.
    #[serde(with = "related_tests::rival_definition_modules::serde_impl")]
    rival_definition_modules: related_tests::RivalDefinitionModules,
    /// Whether some file uses this top-level function in a way the caller walk
    /// does not follow, such as `REG = {"f": f}` (`other_uses.rs`, #20411).
    /// Only filled for the functions whose lines changed.
    #[serde(default)]
    used_otherwise: bool,
    /// For a method whose header line the diff adds: whether a file other
    /// than its own spells its name other than as a method call in a test
    /// file (`method_default::mark_method_uses_elsewhere`, #21821). `None`
    /// when not read.
    #[serde(default)]
    method_named_elsewhere: Option<bool>,
    /// [`Self::used_otherwise`], except that a call `raises(Error, f, ...)` of
    /// a test is no such use. Only for a rule that also refuses every test
    /// file it does not read (`owner_calls_all_read`, #21846).
    #[serde(default)]
    used_beyond_raises: bool,
    /// A test file that may run this top-level function through other code of
    /// that file (`other_uses/test_files.rs`,
    /// #23080). Only filled for a function with a changed line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    test_file_reach: Option<other_uses::test_files::TestFileReach>,
    /// Module-scope literal constants visible in a function/method owner
    /// (not shadowed locally). Empty for class and module owners. Used only
    /// to resolve named predicate boundary operands (`boundary.rs`, #4227).
    module_constants: Vec<module_constants::PythonModuleConstant>,
    /// Same-class methods this method may call through its receiver
    /// (`self.` / `cls.`) or a bound-method alias (`f = self.x`). Empty for
    /// non-methods and `@staticmethod`. Used to relate the tests that call a
    /// same-class caller (`helper_owner_call`, #18332) and to name a Python
    /// transitive-reach limitation on silent `no_static_path` findings (#4765).
    same_class_callees: Vec<String>,
    /// Same-class `getattr(self, "prefix%s" % kind)` name dispatches whose
    /// result this method calls: a method whose name fits one may be the one
    /// it runs. Read only by the same-class caller relation (#18358).
    #[serde(default)]
    same_class_dispatch: Vec<same_class_callees::DispatchPattern>,
    /// Names this function/method body calls as bare `name(` calls, minus
    /// parameters and names it rebinds. Used only to relate a test that calls
    /// a same-module caller of a changed helper (`helper_owner_call`, #4568).
    module_callees: Vec<String>,
    /// The bare `name(` calls of a function whose decorators the adapter can
    /// neither prove transparent nor forwarding, so `module_callees` is empty
    /// for it. Never an edge: it only lets a helper reached solely through
    /// such a caller name a `decorator_indirection` limit instead of reading
    /// as having no test path (#19076).
    #[serde(default)]
    opaque_callees: Vec<String>,
    /// The first decorator of such a function the adapter cannot follow.
    #[serde(default)]
    opaque_decorator: Option<String>,
    /// Names this function's own scope calls as bare `name(` calls: the same
    /// reading as `module_callees`, with nested `def` blocks and `lambda`
    /// tails removed. The route-helper relation (#14150) claims the handler
    /// calls the helper itself, and the dunder limit on a module helper
    /// (#19921) names the dunder as calling it, so a call that runs only if
    /// the function invokes a nested scope does not count for either. Empty
    /// for a route handler that another decorator may wrap.
    route_scope_callees: Vec<String>,
    /// The names among `route_scope_callees` that the handler awaits a call
    /// of: an `await` of a call of that bare name in the handler's own code.
    /// The body of a coroutine function runs through such a call, and through
    /// others that are not read, so the route-helper relation follows an
    /// `async def` helper only through an awaited one (#15882 review). Empty
    /// wherever `route_scope_callees` is.
    route_scope_awaited_callees: Vec<String>,
    /// Names this function/method body loads as values rather than calls (a
    /// dispatch-dict entry, a `functools.partial` argument, a callback), minus
    /// parameters and names it binds. A module-level table the body loads adds
    /// the names that table holds. Used only to name an untraced reach limit on
    /// a function no test calls (#18171).
    #[serde(default)]
    value_refs: Vec<String>,
    /// Names this function/method body calls through a local alias it binds
    /// in its own scope (`parse = parse_basic` then `parse(...)`, #19035).
    /// Read only by the caller walk, which follows such a call as it follows
    /// a bare call: a reach edge, never an oracle. Empty where
    /// `module_callees` is.
    #[serde(default)]
    alias_callees: Vec<String>,
    /// The `from M import name` statements of this function's own scope
    /// whose local name its body calls bare and nothing else in it binds
    /// (`from ._impl import _pick` then `_pick(...)`, #19926). Read only by
    /// the cross-module caller relation (#12955), which follows such a call
    /// as it follows a call under a module-level import: reach, never an
    /// oracle. Empty for routed handlers and where `module_callees` is.
    #[serde(default)]
    local_import_callees: Vec<PythonImport>,
    /// `receiver.name` spellings this function/method body calls as
    /// `receiver.name(`, where `receiver` is one bare name that is not a
    /// parameter and that the body does not rebind. Read only to follow a
    /// helper of another module called through an imported module object
    /// (`from pkg import matrix` then `matrix.delta(...)`, #17854). Empty
    /// where `module_callees` is.
    module_attribute_callees: Vec<String>,
    /// Dotted path of the enclosing classes of a method owner, outermost
    /// first (`Outer.Inner` for `Outer.Inner.__init__`). Empty for other
    /// owners. `qualified_name` keeps only the innermost class.
    class_path: String,
    /// What a function owner's body lets RIPR-SPEC-0238 rule 20 read: its
    /// guarded-return shape as a callee, and whether its parameters hold
    /// their call-site values as a caller (`term_activation.rs`, #6733).
    term_facts: term_activation::PythonTermFacts,
    /// Facts about the owner's class that a dunder-protocol binding needs
    /// (`related_tests.rs`, #9421). Empty until the workspace pass fills it,
    /// which keeps every consumer fail-closed.
    class_facts: related_tests::PythonClassFacts,
    /// Writes to module attributes found in the workspace's other Python
    /// files; only filled for the module owner of a changed file
    /// (`module_value.rs`, #9423).
    foreign_writes: module_value::ForeignWrites,
    /// Owner admitted through a decided interpreter-version condition.
    version_conditional: bool,
    /// Whether a module-level `if` or `try` decides which definition this
    /// owner's name is bound to (`conditional_defs.rs`, #20409).
    #[serde(default)]
    conditional: conditional_defs::ConditionalDefinition,
    /// The click group this top-level function is registered on as a
    /// subcommand, and the name a test passes to the group to reach it
    /// (`cli_subcommand.rs`, #9226). `None` unless the file proves it.
    cli_subcommand: Option<cli_subcommand::CliSubcommand>,
    /// For a nested function owner (`outer.inner`): whether the enclosing
    /// function's own body, outside the nested def, calls it by name. A test
    /// that only calls the enclosing function reaches the nested body only
    /// when this holds (`related_tests.rs`, #12141). `false` for every other
    /// owner, which keeps parent-call reach fail-closed.
    nested_called_by_parent: bool,
    /// For a nested function owner: whether every call the enclosing body
    /// makes is an expression statement of its own, so the nested function's
    /// result never reaches what the enclosing function returns (`classify.rs`,
    /// #12182). `false` for every other owner and for any call whose value may
    /// flow on, which keeps today's reading.
    nested_result_discarded: bool,
    /// For a nested function owner: whether the enclosing function's own body,
    /// outside nested defs, returns it by bare name and never calls it
    /// (`optional` returning `conv`, #21866). `false` for every other owner,
    /// which keeps inline `factory(...)(...)` reach fail-closed.
    #[serde(default)]
    nested_returned_by_parent: bool,
    /// The module's stdlib `click` import alias is bound exactly once at module
    /// scope (`cli_subcommand.rs`, #9226). `cli_runner_invoke` and transparent
    /// click-alias decorators require this; reassigned aliases stay fail-closed.
    #[serde(default)]
    trusted_stdlib_click_alias: bool,
    /// The owner is a route handler whose response body is its returned dict
    /// (#13869): every static route decorator takes only keywords that leave
    /// the body alone (no `response_model` or `response_class`), the return
    /// annotation is absent or a bare `dict`, and the function has exactly one
    /// `return`, of a dict literal with distinct string-literal keys, and no
    /// `yield` or `raise`. A workspace post-pass may withdraw it.
    /// `false` by default, which grants no response-read credit.
    #[serde(default)]
    route_returns_body: bool,
    /// Whether another route can answer the same request, so the registered
    /// handler is not established (#14150). Separate from
    /// `route_returns_body`: a shadowed handler may return no body and still
    /// not be the one that runs.
    #[serde(default)]
    route_dispatch_ambiguous: bool,
    /// The route handler's return annotation is a bare `dict` (#13869). The
    /// workspace post-pass withdraws `route_returns_body` from such an owner
    /// when any source may rebind `dict`, which would make the annotation a
    /// response model; an unannotated handler keeps its credit.
    #[serde(default)]
    route_dict_annotation: bool,
    /// Other names a client may build over to reach this owner's route
    /// application: factories that return it and applications that include
    /// its router (`route_apps.rs`, #14144/#14145). Empty until the
    /// workspace pass fills it, which leaves such clients unidentified.
    #[serde(default)]
    route_app_aliases: Vec<route_apps::RouteAppAlias>,
    /// A class-method owner decorated with a pydantic validator whose
    /// decorator resolves to a `pydantic` import and whose class derives,
    /// within its own module, from `pydantic.BaseModel`
    /// (`decorator_guidance.rs`, #18099). Building the model then runs it.
    /// `false` for every lookalike, which keeps construction reach closed.
    #[serde(default)]
    pydantic_validator: bool,
    /// Registered generated Hypothesis state machines whose class calls this
    /// owner (`generated_machine.rs`, #10761). Empty until the workspace pass
    /// fills it, which keeps every consumer on today's reading.
    #[serde(default)]
    generated_machine_reach: Vec<generated_machine::PythonGeneratedMachineReach>,
    /// Decorators of the owner that a workspace module defines and that hand
    /// the function back, so a call runs its body as written
    /// (`returned_function.rs`, #21266). Empty until the workspace pass fills
    /// it, which keeps the decorator limit.
    #[serde(default)]
    returned_by_decorators: Vec<returned_function::ReturningDecorator>,
}

/// One declared parameter of a Python function owner.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct PythonParameter {
    name: String,
    /// Source text of the default value, when one is declared.
    default: Option<String>,
    /// Keyword-only parameters (after `*` / `*args`) never bind positionally.
    keyword_only: bool,
    /// Positional-only parameters (before `/`) never bind by keyword.
    positional_only: bool,
}

impl PythonOwner {
    fn symbol_id(&self) -> SymbolId {
        SymbolId(format!(
            "python:{}::{}",
            normalized_path(&self.file),
            self.qualified_name
        ))
    }

    fn is_module_owner(&self) -> bool {
        self.qualified_name == "<module>"
    }

    /// Whether this is a class of the module's top level, not a method of it.
    fn is_class_definition(&self) -> bool {
        self.owner_kind.is_none() && !self.is_module_owner() && self.qualified_name == self.name
    }

    fn specificity_rank(&self) -> usize {
        if self.owner_kind.is_some() {
            0
        } else if self.is_module_owner() {
            2
        } else {
            1
        }
    }

    fn span_width(&self) -> usize {
        self.end_line.saturating_sub(self.start_line)
    }

    fn kind_label(&self) -> &'static str {
        match self.owner_kind {
            Some(kind) => kind.as_str(),
            None if self.is_module_owner() => "module_function",
            None => "class",
        }
    }

    /// The class whose dunder method this is, without the classes around it.
    fn dunder_class(&self) -> Option<&str> {
        let dunder =
            self.name.len() > 4 && self.name.starts_with("__") && self.name.ends_with("__");
        let class = self.class_path.rsplit('.').next()?;
        (dunder && !class.is_empty()).then_some(class)
    }

    fn missing_test_reference(&self) -> String {
        if self.is_module_owner() {
            format!("module-level behavior in `{}`", normalized_path(&self.file))
        } else if let Some(class) = self.dunder_class() {
            // Python runs `Box.__init__` for `Box(..)`; no test spells the
            // method's name (#23374).
            format!("`{class}`")
        } else {
            format!("`{}(`", self.name)
        }
    }
}

/// Closed set of Python test frameworks the adapter classifies tests under.
///
/// Every consumer matches this exhaustively, so adding a variant is a compile
/// error until each verify-command, placement and activation site decides it.
/// `capability_disposition_tests` additionally binds each variant to its
/// `python/<framework>/diff/repair_routing` capability cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum PythonFramework {
    Pytest,
    Unittest,
}

impl PythonFramework {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Pytest => "pytest",
            Self::Unittest => "unittest",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct PythonTest {
    name: String,
    qualified_name: String,
    file: PathBuf,
    line: usize,
    body_text: String,
    /// Byte ranges of `body_text` that never run: a falsy literal `if`
    /// body, the rest of a block after an unconditional `return` (#19737).
    /// A call written only there supplies no call row.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    dead_ranges: Vec<(usize, usize)>,
    imports: Vec<PythonImport>,
    decorators: Vec<String>,
    /// Recognized test controls resolved before test-body imports can shadow aliases.
    activation_controls: Vec<test_activation::PythonActivationControl>,
    fixtures: Vec<String>,
    /// Receivers the test's class builds once in a setup hook (`self.stock =
    /// Stock(5)`); empty outside an unambiguous class (#9417).
    setup_receivers: Vec<setup_receivers::SetupReceiver>,
    /// Plain classes the test's module defines, with their own method names
    /// (#17644); shared by every test of the module.
    #[serde(default)]
    module_classes: std::sync::Arc<Vec<local_receivers::TestModuleClass>>,
    /// Definitions the `fixtures` parameters resolve to, in the test's module
    /// or a `conftest.py` up its directory chain. Filled by the workspace
    /// pass (`fixtures.rs`); empty until then.
    fixture_defs: Vec<PythonFixtureDef>,
    /// Same-file value helpers the body calls by bare name (#15350); filled
    /// by `value_helpers.rs` and read only as reach-only relations.
    value_helpers: Vec<std::sync::Arc<value_helpers::PythonValueHelper>>,
    /// Source text of each same-module function and same-class method the
    /// body calls by bare name or through `self.`, followed through their
    /// own such calls (#19495): a helper can replace the owner method on a
    /// receiver it is handed. Read only by the bound-receiver guard.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    replacing_helpers: Vec<String>,
    parametrized: bool,
    /// The original single parametrization is a plain two-argument literal call.
    simple_literal_parametrize: bool,
    /// Argnames a pytest parametrize decorator supplies directly (not routed
    /// to a fixture by `indirect=`); never resolved as fixtures (#4563).
    direct_parametrized: Vec<String>,
    /// The `direct_parametrized` names whose `indirect=` value the read
    /// cannot settle: not resolved as fixtures, but still counted toward the
    /// fixture limit (#10685).
    unsettled_indirect: Vec<String>,
    /// Every argname the test's and its classes' pytest parametrize marks
    /// name, repeats kept: a repeat is a collection error (#10867).
    parametrize_argnames: Vec<String>,
    /// `(argname, callee)` for each argname pytest hands the test directly
    /// and some row of its parametrize table builds with a plain call
    /// (`Duration(years=1)`), unless the body rebinds it. Read only as
    /// reach, never as an oracle.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    parametrized_constructions: Vec<(String, String)>,
    /// Literal `@pytest.mark.parametrize` cases, when statically certain (#4559).
    parametrize: Option<parametrize::PythonParametrizeCases>,
    /// Parameters Hypothesis `@given(...)` supplies (#6601); never fixtures.
    generated_inputs: Vec<String>,
    framework: PythonFramework,
    /// Code of the test's file outside its tests (a `setUp`, a fixture, a
    /// helper, a `pytestmark`) may see a warning or a log record. Filled by
    /// the workspace pass (`message_call.rs`); `false` until then.
    #[serde(skip)]
    file_watches_messages: bool,
    /// A pytest doctest points at a real prompt, but its generated assertion
    /// name is not a selectable pytest function node.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    doctest_example: bool,
    /// Something outside the body may skip or wrap this test (#20409). Set by
    /// the workspace pass, and only for a test that spells the name of a
    /// changed definition that may not exist.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    may_be_skipped: bool,
    assertions: Vec<PythonAssertion>,
    /// Whether RIPR can say this test has no assertion, or only that it
    /// recognized none (#5571).
    assertion_admission: admission::PythonAssertionAdmission,
    /// Modules this test imports by a bare name that resolve to a file or
    /// directory beside the test file (`from runner import run_case` with
    /// `tests/runner.py`): pytest's rootdir insertion makes them importable
    /// and they are test support the single-file scan cannot read. Filled by
    /// the workspace pass (`fixtures.rs`, #5491); empty until then.
    bare_sibling_modules: Vec<PathBuf>,
    /// How the test and its module can rebind names and attributes; guards
    /// module-constant boundary resolution (`boundary.rs`, #4227).
    constant_rebinding: module_constants::PythonTestRebinding,
    /// The module the runner collects this test from, when that is not
    /// `file`: a `test*` member of a mixin class defined in `file` that a
    /// `TestCase` subclass in a sibling test module inherits (#17852, #6650).
    /// `file`, `line` and `body_text` stay where the body is written; the
    /// runner's selector names this module. Filled by the workspace pass
    /// (`imported_mixins.rs`); `None` for every test read in its own module.
    #[serde(default)]
    collected_from: Option<PathBuf>,
    /// The early exit the body always takes, when assertions sit after it
    /// and so never run (#19498). Named by the repair card and next step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    taken_exit: Option<oracles::taken_exit::TakenExit>,
    /// The pytest configuration may turn a warning into a failure
    /// (`filterwarnings = error`, `-W`), so an edit that only adds a
    /// `SyntaxWarning` fails every test (#20843). Filled by the workspace
    /// pass (`collection_config.rs`); `false` until then.
    #[serde(skip)]
    warning_may_fail: bool,
    /// Where the test's Django client requests lead. Filled by the workspace
    /// pass (`django_routes.rs`, #22527); empty until then.
    #[serde(skip)]
    django_requests: django_routes::DjangoRequests,
}

impl PythonTest {
    /// The module the runner collects this test from (`collected_from`, or
    /// the file its body is written in).
    fn collected_file(&self) -> &Path {
        self.collected_from.as_deref().unwrap_or(&self.file)
    }

    /// Whether pytest certainly passes `name`'s parametrize value to the
    /// test itself: a direct argname whose `indirect=` the read settled.
    /// Such a parameter runs no fixture code (#10685).
    fn takes_parametrize_value(&self, name: &str) -> bool {
        self.direct_parametrized.iter().any(|direct| direct == name)
            && !self
                .unsettled_indirect
                .iter()
                .any(|unsettled| unsettled == name)
    }
}

/// A module-level `@pytest.fixture` function: its body is read with the same
/// relation rules as a test body when a test names it as a parameter (#4563).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct PythonFixtureDef {
    /// The public name a test requests; differs from `binding` when the
    /// decorator renames the fixture (`name=`).
    name: String,
    /// The module attribute the def binds, which a later def of the same name
    /// replaces.
    binding: String,
    file: PathBuf,
    body_text: String,
    imports: Vec<PythonImport>,
    /// The class the fixture returns a fresh literal-built instance of
    /// (`return Account(100)`), when that is its whole shape (#9619).
    literal_construction: Option<String>,
    /// The inert test-support class (`CliRunner`) the fixture returns a fresh
    /// literal-built instance of, when that is its whole shape; the
    /// fixture may take a lone unused `request` (#11016).
    inert_tool: Option<String>,
    /// The literal `params=` rows a fixture returning `request.param` hands
    /// the test, one run per row (#9619, `param_fixtures.rs`).
    literal_params: Option<Vec<param_fixtures::FixtureParamRow>>,
    /// Set when attached: no other fixture or hook visible to the test names
    /// this fixture, so the test receives the instance exactly as built.
    isolated: bool,
    /// Set when attached: the `from` imports of the test's module and its
    /// conftest chain, by importing file; each must be the owner's module.
    scope_imports: Vec<(PathBuf, PythonImport)>,
    /// Fixture definitions a route-client fixture's application parameter
    /// resolves through, in order, when attached (#14141). Kept apart from
    /// the test's own `fixture_defs` so following them earns no
    /// `fixture_owner_call` relation.
    #[serde(default)]
    client_fixture_chain: Vec<PythonFixtureDef>,
    /// Set when attached from another file (a `conftest.py`): every dynamic
    /// namespace writer of the test's own module sits in the body of a
    /// top-level `def` nothing else in the file names, so none runs while
    /// pytest collects the module and registers its fixtures (#23798).
    #[serde(default)]
    test_module_writes_late: bool,
    /// The def reads as isolated only because the test requests none of the
    /// on-request fixtures that spell it (#23798).
    #[serde(default)]
    isolated_on_request: bool,
    /// The def carries a decorator besides its fixture decorator. Such a
    /// decorator can replace the value pytest registers, so the recorded body
    /// no longer says what the test receives (#19385).
    #[serde(default)]
    extra_decorators: bool,
    /// The fixture decorator passes `autouse` with anything but a literal
    /// `False`, so pytest may run it for tests that never request it.
    #[serde(default)]
    autouse: bool,
    /// Set when attached, for a route-client fixture: another fixture that can
    /// run in the test spells this fixture's name, so the client the test
    /// receives may be patched before the request (#19385). That covers a
    /// fixture the test requests, and an autouse fixture in the test's module,
    /// its conftest chain, or a workspace module they import. An imported
    /// module this read cannot fully parse counts too.
    #[serde(default)]
    client_patch_possible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct PythonImport {
    imported: String,
    alias: String,
    /// The dotted source module of a `from M import Y` statement (e.g. `src.handler`).
    /// Relative imports are resolved against the importing file when possible (for
    /// example, `from .handler import validate` in `tests/test_api.py` resolves to
    /// `tests.handler`). Empty for a plain `import X`.
    source_module: String,
}

/// A helper's comparison is retained even when its execution/bindings cannot
/// establish effect credit. Named states prevent fallback from laundering it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum PythonHelperOrigin {
    Inline,
    ValueHelper,
    FieldHelperSupported,
    FieldHelperRefused,
}

impl PythonHelperOrigin {
    fn is_helper(self) -> bool {
        self != Self::Inline
    }

    fn effect_only(self) -> bool {
        matches!(self, Self::FieldHelperSupported | Self::FieldHelperRefused)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct PythonAssertion {
    text: String,
    /// The text every alignment gate reads (RIPR-SPEC-0238 rule 4): an
    /// `assert` without its failure message, a comparison call's compared
    /// operands without `msg`, and an exception assertion's `with` item
    /// together with its body. `text` stays the reported oracle.
    gate_text: String,
    /// Byte offset in `gate_text` where the exception body ends, before the
    /// rule 14 comparison is appended (#14754 review). `None` for a
    /// non-exception assertion or a cached fact written before this field.
    #[serde(default)]
    exception_body_end: Option<usize>,
    /// Literal members of a rule 14 membership check on `str(N.value)` /
    /// `str(N.exception)` joined after the `with` item (#17436). Credit
    /// engages only when the changed raise's old message is one member and
    /// its new message is not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exception_message_membership: Option<Vec<String>>,
    /// Comparisons of a local that holds a read of the raised error (#20586).
    /// Credit engages only when one tells the changed raise's old error from
    /// its new one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    exception_local_pins: Vec<message_pin::local_read::LocalPin>,
    /// How many items the `with` header that holds this exception assertion
    /// lists (`with pytest.raises(E), open(path):` lists two). Another item
    /// runs before the body and can raise the expected error itself
    /// (#20167). `None` for an assertion outside a `with` header or a cached
    /// fact written before this field, which the class-build credit reads as
    /// unknown and withholds on.
    #[serde(default)]
    exception_with_items: Option<usize>,
    /// The call a callable-form exception assertion makes
    /// (`assertRaisesRegex(E, 'm', check, 20, n=3)` calls `check(20, n=3)`;
    /// RIPR-SPEC-0238 rule 13), with every argument it passes on.
    callable_call: Option<String>,
    /// The existing helper-resolution pass supplied this assertion. Its
    /// comparison alone does not establish a deferred owner's execution.
    helper_origin: PythonHelperOrigin,
    /// Native assertion/call span, relative to the containing test body.
    #[serde(with = "fact_serde::option_range")]
    source_range: Option<rustpython_parser::text_size::TextRange>,
    /// Only the native operands retained by the oracle gate, never its message.
    #[serde(with = "fact_serde::named_ranges")]
    observed_operands: Vec<(String, rustpython_parser::text_size::TextRange)>,
    line: usize,
    oracle_kind: OracleKind,
    oracle_strength: OracleStrength,
    oracle_shape: PythonOracleShape,
    /// Set for a bare `assert f(lit, ..)` / `assert not f(lit, ..)`: an
    /// assertion on a call whose arguments are all literals. Extraction reads
    /// it as a smoke truthiness check; `bool_oracle` re-reads it as an exact
    /// boolean pin once the callee is known to return `bool`.
    bare_bool_call: Option<PythonBareBoolCall>,
    /// Set for a call shaped like a numpy.testing or assertpy equality
    /// helper (#10936). Extraction cannot tell whether the name is the
    /// library's; `known_equality_helpers` re-reads the assertion as
    /// `assert left == right` once the file's imports prove it.
    known_equality_helper: Option<PythonKnownEqualityHelper>,
    /// Set when rule 25 demoted `f(g(x)) == g(x)`: `f` is the bare callee
    /// whose result the independent `g(x)` pins. The demotion stays for every
    /// other owner; `owner_exact.rs` re-reads it as an exact pin per finding
    /// whose owner is `f` (#9814).
    owner_exact_callee: Option<String>,
    /// Set for `self.assertTrue/assertFalse/assertIs/assertIn/assertNotIn(..)`
    /// whose class visibly keeps unittest's own methods
    /// (`oracles/stock_receivers.rs`). A class that may have its asserts
    /// replaced leaves it false, so the #17344 on-boundary read and the
    /// #17435 membership read only trust a stock call (#17880).
    #[serde(default)]
    stock_unittest_receiver: bool,
}

/// The call under a candidate numpy.testing or assertpy equality helper
/// (`known_equality_helpers.rs`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct PythonKnownEqualityHelper {
    library: KnownEqualityLibrary,
    /// The callable as written: `np.testing.assert_array_equal`, or for
    /// assertpy the `assert_that` it chains from.
    callee: String,
    /// The two compared operands, parenthesized where `==` would regroup.
    left: String,
    right: String,
    /// Whether the test file's imports prove the helper, answered by the
    /// workspace source-fact parse so the credit pass does not parse the file
    /// again (#10914); None until a pass answers it.
    established: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum KnownEqualityLibrary {
    NumpyTesting,
    Assertpy,
}

/// The call under a bare boolean assertion (`bool_oracle.rs`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct PythonBareBoolCall {
    /// The bare callee name; dotted callees are never resolved.
    callee: String,
    /// The call's source text, without the `not`.
    call_text: String,
    /// `Some(b)` for a `True`/`False` literal argument, `None` for any other
    /// argument, by position.
    bool_arguments: Vec<Option<bool>>,
    negated: bool,
    /// The plain-name positional arguments (`f(line)`), in order (#15310).
    /// A call with any is credited only once its test settles every one as
    /// a pytest parametrize argname ([`Self::names_settled`]).
    name_arguments: Vec<String>,
    /// Test extraction proved every name argument is a direct, settled
    /// pytest parametrize argname with recorded cases, that the body does
    /// not rebind and Hypothesis does not generate (#15310).
    names_settled: bool,
    /// Set for `assert recv.m(..)`: [`Self::callee`] is then the method name
    /// and the receiver the class the call is read against (#18687).
    #[serde(default)]
    receiver: Option<PythonBoolReceiver>,
}

/// The receiver of a bare boolean method assertion (`bool_oracle/method.rs`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct PythonBoolReceiver {
    /// The bare class name the receiver is constructed from: spelled inline
    /// (`P("")`), or filled once the test settles a local bound to one call.
    class: String,
    /// The plain local name the call is made on (`p.is_dir()`), when not inline.
    local: Option<String>,
    /// Whether `class` is shown to be the receiver's class.
    settled: bool,
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
enum PythonOracleShape {
    ExactAssertion,
    BoundaryAssertion,
    ExceptionAssertion,
    FieldAssertion,
    OutputAssertion,
    StatusCodeAssertion,
    BroadSmokeAssertion,
    MockExpectation,
    UnknownCustomHelper,
}

impl PythonOracleShape {
    fn as_str(self) -> &'static str {
        match self {
            Self::ExactAssertion => "exact_assertion",
            Self::BoundaryAssertion => "boundary_assertion",
            Self::ExceptionAssertion => "exception_assertion",
            Self::FieldAssertion => "field_assertion",
            Self::OutputAssertion => "output_assertion",
            Self::StatusCodeAssertion => "status_code_assertion",
            Self::BroadSmokeAssertion => "broad_smoke_assertion",
            Self::MockExpectation => "mock_expectation",
            Self::UnknownCustomHelper => "unknown_custom_helper",
        }
    }
}

fn expr_full_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => expr_full_name(attribute.value.as_ref())
            .map(|prefix| format!("{prefix}.{}", attribute.attr)),
        Expr::Call(call) => expr_full_name(call.func.as_ref()),
        _ => None,
    }
}

fn stop_reason_for_python_static_limit(limit: &PythonStaticLimit) -> StopReason {
    match limit.kind {
        StaticLimitKind::DynamicDispatch => StopReason::DynamicDispatchUnresolved,
        StaticLimitKind::PythonTransitiveReachUnresolved => StopReason::TransitiveReachUnresolved,
        _ => StopReason::StaticProbeUnknown,
    }
}

fn python_weak_missing_summary(
    owner: &PythonOwner,
    probe_family: &ProbeFamily,
    strongest_kind: &OracleKind,
) -> String {
    format!(
        "Related Python test reaches `{}` but the strongest extracted oracle is `{}`; add or strengthen a focused assertion for {}.",
        owner.name,
        strongest_kind.as_str(),
        python_family_assertion_target(probe_family)
    )
}

/// The missing summary when related tests assert, but every assertion
/// observes another behavior family than the change (#5572).
fn python_no_family_relevant_missing_summary(
    owner: &PythonOwner,
    probe_family: &ProbeFamily,
    other_kind: &OracleKind,
) -> String {
    format!(
        "Related Python test reaches `{}`, but its assertions observe a different behavior (strongest: `{}`) and none observes the changed {}; add or strengthen a focused assertion for {}.",
        owner.name,
        other_kind.as_str(),
        probe_family.as_str().replace('_', " "),
        python_family_assertion_target(probe_family)
    )
}

fn python_family_assertion_target(probe_family: &ProbeFamily) -> &'static str {
    match probe_family {
        ProbeFamily::Predicate => "the changed boundary",
        ProbeFamily::ReturnValue => "the returned value",
        ProbeFamily::ErrorPath => "the exact exception type/message",
        ProbeFamily::FieldConstruction => "the changed field or object value",
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion => "the changed output/log/call effect",
        ProbeFamily::MatchArm => "the changed match arm",
        ProbeFamily::StaticUnknown => "the changed behavior",
    }
}

fn python_unlinked_owner_next_step(
    owner: &PythonOwner,
    probe_family: &ProbeFamily,
) -> Option<String> {
    // #10708: a directly resolvable owner with no static link is a plain
    // function owner; class-shaped, module, decorated, routed, or otherwise
    // indirected owners stay silent instead of inventing a direct call
    // target. NoStaticPath establishes no statically linked test call, not
    // the universal absence of a test, so the wording names the honest
    // ordered route: add a relevant test/assertion, run the project's native
    // verifier, then refresh. No exact test file or verify command is named:
    // neither is evidenced for an owner with no static link. A text-only
    // mention (an unrelated test that merely names the owner) is not a
    // related test and keeps this generic guidance rather than a credited
    // target.
    if owner.is_module_owner() || owner.owner_kind != Some(OwnerKind::Function) {
        return None;
    }
    // Command-registered functions stay silent: a Typer `@app.command()` (or
    // any decorator) makes the owner a CLI entry, not a directly callable
    // helper under test. A plain helper that merely shares a module with a
    // Typer app keeps guidance — the file-wide receiver list is not evidence
    // the helper itself is registered.
    if !owner.decorators.is_empty()
        || !owner.route_paths.is_empty()
        || !owner.dynamic_route_decorators.is_empty()
    {
        return None;
    }
    let action = match probe_family {
        ProbeFamily::Predicate => "a focused boundary assertion",
        ProbeFamily::ReturnValue => "an exact return-value assertion",
        ProbeFamily::ErrorPath => "an exception assertion",
        ProbeFamily::FieldConstruction => "a field/object assertion",
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion => {
            "an output/log/call-effect assertion"
        }
        ProbeFamily::MatchArm | ProbeFamily::StaticUnknown => "a focused assertion",
    };
    Some(format!(
        "Python preview: no statically linked test calls `{}(`; check the existing tests for a call ripr does not trace, and if none runs it, add a test that calls the changed owner with {action}, run the project's native Python test command, then rerun `ripr check` to refresh the finding.",
        owner.name
    ))
}

/// `unbound_method_owner` is the changed method's qualified name when every
/// related test calls a method of that name on a receiver ripr cannot tie to
/// the owner's class (#19943): there is then no related test to strengthen.
fn python_recommended_next_step(
    class: &ExposureClass,
    owner: &PythonOwner,
    probe_family: &ProbeFamily,
    has_oracle_eligible_relation: bool,
    unbound_method_owner: Option<&str>,
    missing_discriminators: &[MissingDiscriminatorFact],
) -> Option<String> {
    match class {
        ExposureClass::StaticUnknown => None,
        ExposureClass::NoStaticPath => python_unlinked_owner_next_step(owner, probe_family),
        ExposureClass::Exposed => {
            Some("Python preview: changed behavior is observed under a strong oracle; verify the assertion targets the changed behavior.".to_string())
        }
        _ if !has_oracle_eligible_relation => None,
        _ => {
            let missing = &missing_discriminators.first()?.value;
            let assertion = match probe_family {
                ProbeFamily::Predicate => "a focused boundary assertion",
                ProbeFamily::ReturnValue => "an exact return-value assertion",
                ProbeFamily::ErrorPath => "an exception assertion",
                ProbeFamily::FieldConstruction => "a field/object assertion",
                ProbeFamily::SideEffect | ProbeFamily::CallDeletion => {
                    "an output/log/call-effect assertion"
                }
                ProbeFamily::MatchArm | ProbeFamily::StaticUnknown => "a focused assertion",
            };
            Some(match unbound_method_owner {
                Some(method) => format!(
                    "Python preview: ripr cannot tie the related test's call to the changed class; add a test that calls `{method}` on its own class with {assertion} for the missing check `{missing}`."
                ),
                None => format!(
                    "Python preview: strengthen the existing related test with {assertion} for the missing check `{missing}`."
                ),
            })
        }
    }
}

/// Significant identifier and string-literal tokens from a changed source line.
/// These approximate the *changed sink* — the attribute/field/value the change
/// touches — so an oracle that asserts on them is observing the change.
fn significant_change_tokens(line_text: &str) -> Vec<String> {
    const STOP: &[&str] = &[
        "self", "cls", "return", "if", "elif", "else", "while", "for", "def", "none", "true",
        "false", "and", "or", "not", "in", "is", "raise", "assert", "yield", "await", "async",
        "class", "import", "from", "as", "with", "try", "except", "lambda",
    ];
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in line_text.chars() {
        if crate::analysis::is_name_letter(ch) || ch == '_' {
            current.push(ch);
        } else {
            push_identifier(&mut out, &mut current, STOP);
        }
    }
    push_identifier(&mut out, &mut current, STOP);
    for quote in ['"', '\''] {
        for (index, part) in line_text.split(quote).enumerate() {
            if index % 2 == 1 && part.len() >= 2 {
                out.push(part.to_string());
            }
        }
    }
    out
}

fn push_identifier(out: &mut Vec<String>, current: &mut String, stop: &[&str]) {
    if current.len() >= 3
        && !stop.contains(&current.to_ascii_lowercase().as_str())
        && !current.chars().all(|c| c.is_ascii_digit())
    {
        out.push(current.clone());
    }
    current.clear();
}

/// How one file's facts were obtained, for the `-v` fact-cache counters.
enum FactLookup {
    /// The store was not consulted (unusable base or a lossy path).
    Skipped,
    Hit,
    Miss {
        stored: Result<bool, String>,
    },
    Corrupt {
        stored: Result<bool, String>,
    },
}

impl FactLookup {
    fn count(&self, stats: &mut PreviewFactCacheStats) {
        let stored = match self {
            Self::Skipped => return,
            Self::Hit => {
                stats.hits += 1;
                return;
            }
            Self::Miss { stored } => stored,
            Self::Corrupt { stored } => {
                stats.corrupt_ignored += 1;
                stored
            }
        };
        stats.misses += 1;
        match stored {
            Ok(true) => stats.stores += 1,
            Ok(false) => {}
            Err(_) => stats.store_errors += 1,
        }
    }
}

/// `relative`'s facts from the store when a content-keyed envelope admits
/// them, else a fresh extraction that is then persisted (#10914).
fn stored_or_extracted_facts(
    store: Option<&PythonFileFactStore>,
    root: &Path,
    relative: &Path,
    source: &str,
) -> (source_facts::PythonSourceFacts, FactLookup) {
    // An envelope is named by the normalized path; a Unix filename holding a
    // literal backslash (or a non-UTF-8 name) would share one with its folded
    // twin, so such a file is neither read nor persisted (as in #10725).
    let lossless = relative
        .to_str()
        .is_some_and(|path| cfg!(windows) || !path.contains('\\'));
    let Some(store) = store.filter(|_| lossless) else {
        return (
            extract_workspace_source_facts(relative, source),
            FactLookup::Skipped,
        );
    };
    let key = fact_store::PythonFileFactKey::new(relative, source, root);
    let corrupt = match store.load(&key) {
        crate::analysis::seam_cache::CacheLoad::Hit(facts) => {
            debug_assert_eq!(
                facts,
                fact_store::served_view(extract_workspace_source_facts(relative, source)),
                "a stored envelope served facts a fresh extraction of {} does not produce",
                relative.display()
            );
            return (facts, FactLookup::Hit);
        }
        crate::analysis::seam_cache::CacheLoad::Miss => false,
        crate::analysis::seam_cache::CacheLoad::CorruptIgnored { .. } => true,
    };
    let facts = extract_workspace_source_facts(relative, source);
    let stored = store.store(&key, &facts);
    let lookup = if corrupt {
        FactLookup::Corrupt { stored }
    } else {
        FactLookup::Miss { stored }
    };
    (facts, lookup)
}

fn parse_budget_limitation(
    relative: &Path,
    facts: &source_facts::PythonSourceFacts,
) -> Result<Option<AnalysisLimitation>, String> {
    let Some(detail) = facts.limitations.iter().find_map(|limitation| {
        limitation
            .evidence
            .split_once("parse_budget:")
            .map(|(_, rest)| format!("parse_budget: {}", rest.trim()))
    }) else {
        return Ok(None);
    };
    let portable = normalized_path(relative);
    let probable_fixture = crate::config::is_probable_fixture_or_data_path(relative);
    let bounded_detail = if probable_fixture {
        format!("{portable} looks like a fixture or data file; {detail}")
    } else {
        detail
    }
    .chars()
    .take(crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS)
    .collect::<String>();
    let recovery = if probable_fixture {
        AnalysisRecovery::new(
            AnalysisRecoveryKind::DeclarePreviewExcludedPatterns,
            "The Python preview adapter hit a parse budget on a file that looks like fixture or data content you typically should not rewrite. Add a repository-relative glob under `[languages.python] excluded_file_patterns` (for example `tests/syntax-tests/**`) to omit it from preview-language indexing, then re-run the analysis.",
        )?
    } else {
        let long_number = bounded_detail.contains("decimal integer literal");
        AnalysisRecovery::new(
            AnalysisRecoveryKind::Retry,
            if long_number {
                "Shorten the decimal number, for example by computing it or by reading it from a file, then re-run the analysis."
            } else {
                "Split or simplify the deeply nested Python expression, operator chain, or elif chain, then re-run the analysis."
            },
        )?
    };
    Ok(Some(
        AnalysisLimitation::new(
            AnalysisLimitationKind::LanguageScopeUnsupported,
            AnalysisStage::LanguageAdapter,
            recovery,
        )
        .with_path(portable)?
        .with_affected_items(1)?
        .with_detail(bounded_detail)?,
    ))
}

fn identity_context_limitation(relative: &Path) -> Result<AnalysisLimitation, String> {
    let portable = normalized_path(relative);
    let limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::ProducerFailure,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(AnalysisRecoveryKind::InspectFailure,
            "Restore matching, lexable Python source for the diff and re-run the analysis.")?,
    ).with_affected_items(1)?.with_detail(format!(
        "{portable}: Python source identity context was unavailable or did not match the diff; findings for this file were withheld."
    ))?;
    Ok(limitation
        .clone()
        .with_path(&portable)
        .unwrap_or(limitation))
}

/// One typed `producer_failure` per changed Python file the facts producer
/// could not parse (#6824). The repo-mode evidence producer already types
/// this failure (`source_facts_parse_error`, #3554 PR B), but the PR-local
/// diff/worktree pass used to drop it, so a syntax error in the edited file
/// collapsed the run into a complete, limitations-empty
/// `no_behavioral_candidates` zero. The shape mirrors the Rust lexical
/// fallback parity limitation (`producer_failure` / `language_adapter` /
/// `inspect_failure`, `crates/ripr/src/analysis/language/rust/mod.rs`).
fn source_fact_parse_error_limitation(
    relative: &Path,
    source: Option<&str>,
    facts: &source_facts::PythonSourceFacts,
) -> Result<Option<AnalysisLimitation>, String> {
    let Some(parse_error) = source_facts::source_facts_syntax_parse_error(facts) else {
        return Ok(None);
    };
    let portable = normalized_path(relative);
    let reason = parse_error
        .evidence
        .strip_prefix("source_fact_parse_error: ")
        .unwrap_or(parse_error.evidence.as_str());
    // #17648: valid Python 3.14 that the parser does not read is not a
    // syntax error the user should fix.
    let pep758 = source.is_some_and(|source| pep758_except_at_error(source, reason));
    let cause = if pep758 {
        format!(
            "the Python parser does not read Python 3.14 `except A, B:` without parentheses \
             (PEP 758) and stopped there ({reason})"
        )
    } else {
        format!("the Python parser reported a syntax error ({reason})")
    };
    let detail = format!(
        "{portable}: {cause}, so no source facts \
         were extracted; this file's changed lines seed no probe shapes and can lose its \
         related tests, so its findings are incomplete."
    )
    .chars()
    .take(crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS)
    .collect::<String>();
    let limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::ProducerFailure,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::InspectFailure,
            if pep758 {
                crate::analysis_outcome::PYTHON_PEP758_EXCEPT_RECOVERY
            } else {
                crate::analysis_outcome::PYTHON_PARSE_FAILURE_RECOVERY
            },
        )?,
    )
    .with_affected_items(1)?
    .with_detail(detail)?;
    // A path the portable-path rules reject (a legal Unix filename spelled
    // like a Windows drive path, for example) still gets the limitation;
    // the detail already names it (mirrors the Rust parity limitation).
    let limitation = match limitation.clone().with_path(&portable) {
        Ok(with_path) => with_path,
        Err(_) => limitation,
    };
    Ok(Some(limitation))
}

/// Whether the parse error `reason` points (by its `byte offset N`) into a
/// line that is an `except` or `except*` clause naming several types with a
/// top-level comma and no enclosing parentheses: Python 3.14's PEP 758 form,
/// which rustpython-parser rejects (#17648).
fn pep758_except_at_error(source: &str, reason: &str) -> bool {
    let Some(offset) = reason.rsplit_once("byte offset ").and_then(|(_, rest)| {
        rest.split(|ch: char| !ch.is_ascii_digit())
            .next()
            .and_then(|digits| digits.parse::<usize>().ok())
    }) else {
        return false;
    };
    let Some(before) = source.get(..offset.min(source.len())) else {
        return false;
    };
    let line_start = before.rfind('\n').map_or(0, |index| index + 1);
    let line = source[line_start..].lines().next().unwrap_or_default();
    pep758_except_clause(line)
}

fn pep758_except_clause(line: &str) -> bool {
    let Some(rest) = line.trim_start().strip_prefix("except") else {
        return false;
    };
    let rest = rest.strip_prefix('*').unwrap_or(rest);
    if !rest.starts_with(char::is_whitespace) {
        return false;
    }
    // The clause ends at the first colon outside brackets, so a slice in a
    // type expression (`errors.A[1:2]`) stays part of the types. A stray
    // closer means the line is not a well-formed clause.
    let mut depth = 0usize;
    let mut top_level_comma = false;
    let mut end = None;
    for (index, ch) in rest.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                let Some(outer) = depth.checked_sub(1) else {
                    return false;
                };
                depth = outer;
            }
            ',' if depth == 0 => top_level_comma = true,
            ':' if depth == 0 => {
                end = Some(index);
                break;
            }
            _ => {}
        }
    }
    let Some(end) = end else {
        return false;
    };
    let types = rest[..end].trim();
    if !top_level_comma || types.split_whitespace().any(|word| word == "as") {
        return false;
    }
    // #17710 review: a top-level comma alone also matches real syntax errors
    // such as `except A,, B:`. Name PEP 758 only when the parenthesized
    // rewrite the recovery suggests parses; otherwise keep the ordinary
    // parse-failure recovery.
    let rewrite = format!("try:\n    pass\nexcept ({types}):\n    pass\n");
    crate::analysis::language::python::rustpython_substrate::parse(
        &rewrite,
        rustpython_parser::Mode::Module,
        "<pep758-rewrite>",
    )
    .is_ok()
}

impl LanguageAdapter for PythonAdapter {
    fn accepts_path(&self, path: &Path) -> bool {
        matches!(route(path), Some(LanguageId::Python))
    }

    fn analyze_diff(
        &self,
        options: &AnalysisOptions,
        _oracle_policy: &OraclePolicy,
        changed_files: &[ChangedFile],
    ) -> Result<LanguageDiffResult, String> {
        PythonAdapter::analyze_diff_with_limits(
            options,
            changed_files,
            PythonDiffWalkLimits::from_env(),
        )
    }

    fn analyze_repo(
        &self,
        options: &AnalysisOptions,
        _oracle_policy: &OraclePolicy,
    ) -> Result<LanguageRepoResult, String> {
        // #2109: the shared repo working-set override bounds the run before
        // any read; an invalid override fails closed as a named error.
        let working_set_limit = repo::repo_working_set_limit()?;
        PythonAdapter::analyze_repo_with_limit(&options.root, working_set_limit)
    }
}

impl PythonAdapter {
    /// The deterministic diff-mode core of [`LanguageAdapter::analyze_diff`]
    /// with the workspace-walk bounds injected (mirrors
    /// [`PythonAdapter::analyze_repo_with_limit`]: `analyze_diff` resolves
    /// the environment, this entry point carries the bounds, so tests can
    /// inject tiny caps without `set_var`, which edition 2024 forbids).
    ///
    /// The bounded walk (`bounded_read.rs`, mirroring the TypeScript
    /// adapter's bounded pattern) caps the discovered-file count, then reads
    /// every retained source ONCE under a per-file cap and an aggregate
    /// byte budget. Files refused by any bound, and unreadable files the
    /// diff touches, become named typed limitations — never silent skips.
    pub(in crate::analysis::language::python) fn analyze_diff_with_limits(
        options: &AnalysisOptions,
        changed_files: &[ChangedFile],
        walk_limits: PythonDiffWalkLimits,
    ) -> Result<LanguageDiffResult, String> {
        Self::analyze_diff_with_handwritten(
            options,
            changed_files,
            walk_limits,
            &crate::config::PythonLanguageConfig::default(),
        )
    }

    /// [`analyze_diff_with_handwritten`] with the environment-resolved walk
    /// bounds, for callers outside the Python module (the pipeline) that
    /// cannot name the crate-private [`PythonDiffWalkLimits`] type.
    pub(crate) fn analyze_diff_with_handwritten_env(
        options: &AnalysisOptions,
        changed_files: &[ChangedFile],
        python_config: &crate::config::PythonLanguageConfig,
    ) -> Result<LanguageDiffResult, String> {
        Self::analyze_diff_with_handwritten(
            options,
            changed_files,
            PythonDiffWalkLimits::from_env(),
            python_config,
        )
    }

    /// [`analyze_diff_with_limits`] plus the `[languages.python]`
    /// declarations (#7386, #5380): exact hand-written paths admitted past
    /// excluded-directory conventions and configured exclusion globs omitted
    /// from preview indexing.
    pub(in crate::analysis::language::python) fn analyze_diff_with_handwritten(
        options: &AnalysisOptions,
        changed_files: &[ChangedFile],
        walk_limits: PythonDiffWalkLimits,
        python_config: &crate::config::PythonLanguageConfig,
    ) -> Result<LanguageDiffResult, String> {
        // A previous run's facts are freed before this run builds its own
        // (sequential callers; see `teardown` for concurrent ones).
        teardown::await_previous();
        // Changed files are the subject of the diff, so the cap only ever
        // refuses context around them (#10461). The walk streams into a
        // bounded selection so discovery memory stays at the cap rather
        // than the workspace size (#10594).
        let changed_walk_paths: BTreeSet<String> = changed_files
            .iter()
            .map(|changed| normalized_path(&changed.path))
            .collect();
        let mut selection =
            WorkspaceFileSelection::new(walk_limits.max_workspace_files, |file: &Path| {
                changed_walk_paths.contains(&normalized_path(file))
            });
        let mut walk_stats = super::first_test::PythonWorkspaceWalkStats::default();
        visit_workspace_with_handwritten(
            &options.root,
            &options.root,
            &python_config.handwritten_files,
            &python_config.excluded_file_patterns,
            &mut walk_stats,
            &mut |file| selection.push(file),
        );
        let (mut workspace_files, mut refused_files) = selection.finish();
        // Past the cap, spend it on the files whose text can reach the diff
        // instead of the earliest paths (#10785). The second walk holds every
        // path, so it runs only below the scan's own file bound.
        let mut reach = None;
        if refused_files > 0
            && workspace_files.len() + refused_files <= workspace_reach::MAX_SCANNED_FILES
        {
            let mut discovered = Vec::new();
            visit_workspace_with_handwritten(
                &options.root,
                &options.root,
                &python_config.handwritten_files,
                &python_config.excluded_file_patterns,
                &mut walk_stats,
                &mut |file| discovered.push(file),
            );
            reach = workspace_reach::admit_by_reach(
                &options.root,
                discovered,
                changed_files,
                &changed_walk_paths,
                walk_limits.max_workspace_files,
                walk_limits.max_file_read_bytes,
            );
            if let Some(admission) = &reach {
                workspace_files = admission.kept.clone();
                refused_files = admission.discovered.len() - admission.kept.len();
            }
        }
        let changed_sources: Vec<&Path> = changed_files
            .iter()
            .map(|changed| changed.path.as_path())
            .collect();
        let workspace_read = read_diff_sources_capped(
            &options.root,
            &workspace_files,
            &changed_sources,
            walk_limits.max_file_read_bytes,
            walk_limits.max_workspace_read_bytes,
        );
        let mut all_owners: Vec<PythonOwner> = Vec::new();
        let mut all_tests: Vec<PythonTest> = Vec::new();
        // Functions of files named like a test (#20405).
        let mut test_file_functions: Vec<PythonOwner> = Vec::new();
        let mut fixture_defs_by_file: BTreeMap<PathBuf, Vec<PythonFixtureDef>> = BTreeMap::new();
        let mut fixture_side_by_file: BTreeMap<PathBuf, fixtures::FixtureSideEffects> =
            BTreeMap::new();
        let mut substitution_by_file: BTreeMap<PathBuf, fixture_substitution::SubstitutionScope> =
            BTreeMap::new();
        // Conftests that install implicit setup around tests (#6657).
        let mut implicit_conftests: BTreeSet<PathBuf> = BTreeSet::new();
        let mut reach_conftests: BTreeSet<PathBuf> = BTreeSet::new();
        let mut helper_modules_by_file: BTreeMap<PathBuf, helper_assertions::PythonHelperModule> =
            BTreeMap::new();
        let mut docstring_ranges_by_file: BTreeMap<PathBuf, Vec<RangeInclusive<usize>>> =
            BTreeMap::new();
        let mut star_facts_by_file: BTreeMap<PathBuf, reexports::PrimedStarFacts> = BTreeMap::new();
        let mut route_apps_by_file: BTreeMap<PathBuf, route_apps::RouteAppFacts> = BTreeMap::new();
        let mut derived_bindings_by_file: BTreeMap<PathBuf, derived_expectation::FileBindings> =
            BTreeMap::new();
        let mut foreign_prior_by_file: BTreeMap<PathBuf, module_value::PriorFileFacts> =
            BTreeMap::new();
        let mut import_ranges_by_file: BTreeMap<PathBuf, Vec<RangeInclusive<usize>>> =
            BTreeMap::new();
        let mut module_attribute_writes: Vec<(
            PathBuf,
            Vec<module_constants::PythonModuleAttributeWrite>,
        )> = Vec::new();
        let mut exported_mixin_tests: BTreeMap<PathBuf, imported_mixins::ExportedMixins> =
            BTreeMap::new();
        let mut imported_mixin_uses: Vec<(PathBuf, Vec<imported_mixins::PythonImportedMixinUse>)> =
            Vec::new();
        let mut imported_base_tests: Vec<(PathBuf, project_case_bases::ImportedBaseTests)> =
            Vec::new();
        let mut generated_machines_by_file: BTreeMap<
            PathBuf,
            Vec<generated_machine::PythonGeneratedMachine>,
        > = BTreeMap::new();
        let mut limitations = Vec::new();
        let mut parse_failure_paths = BTreeSet::new();
        let mut unparsed_tests = Vec::new();
        // The diff-scoped limitation set describes the changed scope (the
        // read-failure disclosure model below); parse-failure promotions
        // bind to the same admitted changed paths.
        let changed_paths: Vec<String> = changed_files
            .iter()
            .map(|changed| normalized_path(&changed.path))
            .collect();
        // Fact extraction is per-file and pure, so each bounded batch runs on
        // the rayon workers (#10441: most of a large workspace's run) and is
        // then folded sequentially before the next starts. Indexed collection
        // keeps workspace order, so the fold sees exactly the sequential
        // order, and at most one batch of unfolded facts is held at a time.
        let token = crate::analysis::cancellation::current_token();
        // #10914: persistent per-file fact store. A content-keyed hit serves
        // the file's facts without parsing it; a miss or a corrupt entry
        // extracts and persists. An unusable base is reported once and
        // nothing is read or stored.
        let fact_store = PythonFileFactStore::at(&options.root);
        let mut fact_cache_stats = PreviewFactCacheStats::zero_work();
        fact_cache_stats.unusable_base = fact_store.unusable_base_reason().map(str::to_owned);
        let fact_store_usable = fact_cache_stats.unusable_base.is_none();
        for batch in workspace_files.chunks(FACT_EXTRACTION_BATCH_FILES) {
            let extracted: Vec<(&PathBuf, _, FactLookup)> = batch
                .par_iter()
                .filter_map(|relative| {
                    let source = workspace_read.sources.get(relative)?;
                    let (facts, lookup) =
                        crate::analysis::cancellation::with_optional_token(token.as_ref(), || {
                            stored_or_extracted_facts(
                                fact_store_usable.then_some(&fact_store),
                                &options.root,
                                relative,
                                source,
                            )
                        });
                    Some((relative, facts, lookup))
                })
                .collect();
            for (relative, mut facts, lookup) in extracted {
                lookup.count(&mut fact_cache_stats);
                debug_assert!(source_fact_snapshot_observation(&facts) > 0);
                if let Some(limitation) = parse_budget_limitation(relative, &facts)? {
                    limitations.push(limitation);
                }
                // #6824: a syntax error in a changed file must surface as a
                // named producer failure, never as a silent complete zero. An
                // unchanged file's parse failure stays out of the diff-scoped
                // limitation set (its context loss matches the Rust twin's
                // unchanged-file behavior).
                let changed_file = changed_paths
                    .iter()
                    .any(|changed| changed == &normalized_path(relative));
                if changed_file
                    && let Some(limitation) = source_fact_parse_error_limitation(
                        relative,
                        workspace_read.sources.get(relative).map(String::as_str),
                        &facts,
                    )?
                {
                    parse_failure_paths.insert(normalized_path(relative));
                    limitations.push(limitation);
                }
                // #21360: an unchanged test file that does not parse keeps no
                // tests; it is disclosed below if it calls a finding's owner.
                if !changed_file
                    && source_utils::is_test_file(relative)
                    && let Some(parse_error) = source_facts::source_facts_syntax_parse_error(&facts)
                {
                    unparsed_tests.push(super::unparsed_test_files::UnparsedTestFile {
                        path: normalized_path(relative),
                        reason: parse_error
                            .evidence
                            .strip_prefix("source_fact_parse_error: ")
                            .unwrap_or(parse_error.evidence.as_str())
                            .to_string(),
                        source_key: relative.clone(),
                    });
                }
                if facts.route_apps != route_apps::RouteAppFacts::default() {
                    route_apps_by_file
                        .insert(relative.clone(), std::mem::take(&mut facts.route_apps));
                }
                if let Some(star) = &facts.star_facts {
                    star_facts_by_file.insert(relative.clone(), star.clone());
                }
                if let Some(bindings) = facts.derived_bindings.take() {
                    derived_bindings_by_file.insert(relative.clone(), bindings);
                }
                foreign_prior_by_file.insert(
                    relative.clone(),
                    module_value::PriorFileFacts {
                        assigned: facts.assigned_attributes.clone(),
                        lexes: facts.foreign_lexes.clone(),
                    },
                );
                docstring_ranges_by_file
                    .insert(relative.clone(), facts.docstring_line_ranges.clone());
                import_ranges_by_file.insert(relative.clone(), facts.import_line_ranges.clone());
                if !facts.fixtures.is_empty() {
                    fixture_defs_by_file.insert(relative.clone(), facts.fixtures.clone());
                }
                if facts.substitution_scope != fixture_substitution::SubstitutionScope::default() {
                    substitution_by_file.insert(relative.clone(), facts.substitution_scope.clone());
                }
                let side = fixtures::side_effects_of(&facts);
                // Even an empty package initializer establishes the root of a
                // fixture-free import such as `from idioms import memo`.
                if side != fixtures::FixtureSideEffects::default()
                    || relative
                        .file_name()
                        .is_some_and(|name| name == "__init__.py" || name == "os.py")
                {
                    fixture_side_by_file.insert(relative.clone(), side);
                }
                helper_modules_by_file.insert(relative.clone(), facts.helper_module.clone());
                // A conftest with implicit setup, or one that only partly parsed,
                // may assert around every test below it.
                if facts.conftest_implicit_setup
                    || (relative.file_name().and_then(|name| name.to_str()) == Some("conftest.py")
                        && !facts.limitations.is_empty())
                {
                    implicit_conftests.insert(relative.clone());
                }
                if facts.conftest_declares_fixture_or_hook
                    || (relative.file_name().and_then(|name| name.to_str()) == Some("conftest.py")
                        && !facts.limitations.is_empty())
                {
                    reach_conftests.insert(relative.clone());
                }
                module_attribute_writes.push((relative.clone(), facts.module_attribute_writes));
                if is_test_file(relative) {
                    if !facts.generated_machines.is_empty() {
                        generated_machines_by_file
                            .insert(relative.clone(), facts.generated_machines);
                    }
                    test_file_functions.extend(facts.owners);
                    all_tests.extend(facts.tests);
                    if !facts.exported_mixin_tests.is_empty() {
                        exported_mixin_tests.insert(
                            relative.clone(),
                            imported_mixins::ExportedMixins {
                                tests: facts.exported_mixin_tests,
                                overriding: facts.overriding_mixins,
                            },
                        );
                    }
                    if !facts.imported_base_tests.tests.is_empty() {
                        imported_base_tests.push((relative.clone(), facts.imported_base_tests));
                    }
                    if !facts.imported_mixin_uses.is_empty() {
                        imported_mixin_uses.push((relative.clone(), facts.imported_mixin_uses));
                    }
                } else {
                    all_owners.extend(facts.owners);
                }
            }
        }
        // Before every pass that reads tests: an inherited test is one more
        // test of its consumer class (#17852).
        imported_mixins::attach_imported_mixin_tests(
            &mut all_tests,
            &imported_mixin_uses,
            &exported_mixin_tests,
            // A module that exists but was not read still makes the name
            // ambiguous.
            |path| workspace_read.sources.contains_key(path) || exists_at(&options.root.join(path)),
        );
        // A class whose imported base is a unittest case has tests too
        // (#21496).
        project_case_bases::attach_imported_base_tests(
            &mut all_tests,
            imported_base_tests,
            &workspace_read.sources,
        );
        // Before every reader of the test list: a class that no runner
        // collects contributes no test (#17880).
        plain_case_bases::drop_tests_of_plain_case_base_classes(
            &mut all_tests,
            &workspace_read.sources,
            &options.root,
        );
        plain_case_bases::mark_unrun_case_bodies(&mut all_tests, &workspace_read.sources);
        // A function nothing in its test file runs is read again when
        // something outside the file may run it (#22204).
        helper_inline::read_again_when_named_elsewhere(
            &mut all_tests,
            &workspace_read.sources,
            refused_files > 0
                || !workspace_read.limits.is_empty()
                || !workspace_read.io_failures.is_empty(),
        );
        test_activation::apply_imported_marks(&mut all_tests, &workspace_read.sources);
        fixtures::attach_fixture_defs(&mut all_tests, &fixture_defs_by_file);
        helper_assertions::apply_helper_assertions(&mut all_tests, &helper_modules_by_file);
        // `from . import X` where the test package's `__init__.py` binds `X`
        // by import (#13927). After the helper substitution, which keeps its
        // own stricter module-attribute rule (RIPR-SPEC-0238 rule 32), and
        // before every reach and oracle reader of test imports.
        package_aliases::apply_package_import_aliases(
            &mut all_tests,
            &workspace_read.sources,
            |path| exists_at(&options.root.join(path)),
        );
        // A chain conftest that exists but was never read (capped, excluded or
        // unreadable) cannot be ruled out.
        let unreadable_conftest = |conftest: &Path| {
            !workspace_read.sources.contains_key(conftest)
                && crate::analysis::committed_source::is_file_at(&options.root.join(conftest))
        };
        fixture_substitution::apply_fixture_substitution(
            &mut all_tests,
            &substitution_by_file,
            unreadable_conftest,
        );
        fixtures::mark_isolated_fixture_defs(
            &mut all_tests,
            &fixture_defs_by_file,
            &fixture_side_by_file,
            unreadable_conftest,
            |file| workspace_read.sources.get(file).map(String::as_str),
        );
        fixtures::withhold_on_request_under_usefixtures(&mut all_tests, |dir| {
            collection_config::config_names_usefixtures(&options.root, dir)
        });
        param_fixtures::apply_literal_param_fixtures(&mut all_tests);
        fixtures::taint_admission_by_conftest(
            &mut all_tests,
            &implicit_conftests,
            unreadable_conftest,
        );
        fixtures::mark_implicit_reach_by_conftest(
            &mut all_tests,
            &reach_conftests,
            unreadable_conftest,
        );
        fixtures::taint_admission_by_conftest_declarations(
            &mut all_tests,
            &reach_conftests,
            unreadable_conftest,
        );
        fixtures::record_bare_sibling_imports(&mut all_tests, |path| {
            crate::analysis::disk_spelling::exists_exactly(&options.root.join(path))
        });
        let package_star_exports =
            module_constants::package_star_export_modules(&workspace_read.sources);
        if !package_star_exports.is_empty() {
            module_constants::expand_star_import_module_reach(
                &mut module_attribute_writes,
                &package_star_exports,
            );
        }
        module_constants::apply_foreign_module_attribute_writes(
            &mut all_tests,
            &module_attribute_writes,
        );
        print_readers::mark_output_reads(&mut all_tests, &workspace_read.sources, |file| {
            changed_paths.contains(&normalized_path(file))
        });
        collection_config::apply_collection_config(
            &mut all_tests,
            &workspace_read.sources,
            &options.root,
        );
        message_call::mark_watching_files(&mut all_tests, &workspace_read.sources);
        // Project-relative names (#13675) are indexed before the re-export
        // pass so a nested project's initializer may name its modules by them
        // (`from pkg.core import limit`, #13737).
        let mut project_names = related_tests::ProjectNameIndex::build(
            reach
                .as_ref()
                .map_or(&workspace_files, |admission| &admission.discovered)
                .iter()
                .filter(|file| !is_test_file(file)),
            |path| exists_at(&options.root.join(path)),
        );
        // An absolute project-relative name is followed only when no other
        // file yields it, which a capped inventory cannot show: without the
        // reach walk's complete discovery, a run that refused files offers the
        // re-export pass no project names.
        let inventory_complete = reach.is_some() || refused_files == 0;
        reexports::apply_package_reexports(
            &mut all_owners,
            |file| workspace_read.sources.get(file).map(String::as_str),
            &|file| star_facts_by_file.get(file),
            inventory_complete.then_some(&project_names),
            &workspace_files,
        );
        credit_extracted_oracles(
            &options.root,
            &mut all_tests,
            &all_owners,
            |file| workspace_read.sources.get(file).map(String::as_str),
            |file| derived_bindings_by_file.get(file),
        );
        bool_oracle::mark_replaced_method_owners(
            &mut all_owners,
            |file| changed_paths.contains(&normalized_path(file)),
            |file| workspace_read.sources.get(file).map(String::as_str),
        );
        // Rival src-layout modules are found by path, so an over-cap run still
        // sees every discovered module, read or not.
        related_tests::apply_src_module_ambiguity(
            &mut all_owners,
            reach
                .as_ref()
                .map_or(&workspace_files, |admission| &admission.discovered)
                .iter()
                .filter(|file| !is_test_file(file)),
        );
        related_tests::apply_project_module_names_with(
            &mut all_owners,
            &mut project_names,
            |path| exists_at(&options.root.join(path)),
        );
        // Test-local helper modules are found by path as well (#13706); every
        // discovered file counts, test files included.
        related_tests::apply_test_local_shadows(
            &mut all_owners,
            reach
                .as_ref()
                .map_or(&workspace_files, |admission| &admission.discovered)
                .iter(),
        );
        let test_file_definitions = related_tests::own_definitions::own_definitions(
            test_file_functions,
            &all_owners,
            |file| workspace_read.sources.get(file).map(String::as_str),
        );
        related_tests::apply_rival_modules_with_test_files(&mut all_owners, &test_file_definitions);
        related_tests::apply_class_facts(&mut all_owners);
        bool_oracle::mark_repair_blocked_by_runtime_rewrite(
            &mut all_owners,
            |file| changed_paths.contains(&normalized_path(file)),
            &|file| workspace_read.sources.get(file).map(String::as_str),
        );
        // A client over a factory that returns a route's application, or over
        // an application that includes its router, is identified through
        // these aliases (#14144, #14145).
        route_apps::apply_route_app_aliases(&mut all_owners, &route_apps_by_file);
        // Django keeps its routes apart from the views (#22527).
        django_routes::attach_django_requests(
            &mut all_tests,
            &changed_files
                .iter()
                .map(|changed| changed.path.as_path())
                .collect(),
            &workspace_read.sources,
        );
        // A rival route in an unread file cannot be ruled out, so a partial
        // walk or read refuses the route-response credit, as does any source
        // that reshapes responses or registers unrecorded routes (#13869).
        // Every route decorator line of every read source (test files
        // included, whose owners are not collected) is counted against the
        // routes the owners record; a file that failed to parse records none.
        related_tests::apply_route_overlaps(
            &mut all_owners,
            refused_files != 0
                || !workspace_read.limits.is_empty()
                || !workspace_read.io_failures.is_empty()
                || !parse_failure_paths.is_empty()
                || workspace_read
                    .sources
                    .values()
                    .any(|source| related_tests::workspace_reshapes_responses(source))
                || related_tests::workspace_registers_routes_indirectly(
                    workspace_read.sources.values().map(String::as_str),
                ),
            workspace_read
                .sources
                .values()
                .map(|source| related_tests::route_decorator_lines(source))
                .sum(),
        );
        related_tests::withdraw_dict_annotated_routes(
            &mut all_owners,
            workspace_read
                .sources
                .values()
                .any(|source| related_tests::rebinds_builtin_dict(source)),
        );

        // Walk-count cap disclosure: one named limitation carrying the
        // refused count, mirroring the TypeScript adapter's
        // `DiffScopeOversized` truncated-scan disclosure.
        // With a reach admission, only refused files that may reach the diff
        // leave it partial; the rest name nothing the diff changes.
        let refused_may_reach = reach
            .as_ref()
            .map_or(refused_files, |admission| admission.refused_reaching);
        if refused_may_reach > 0 {
            let detail = match &reach {
                None => format!(
                    "python workspace walk reached the {}-file cap ({PYTHON_MAX_WORKSPACE_FILES_ENV}); {refused_files} discovered .py file(s) were not analyzed; changed .py files are kept past this cap.",
                    walk_limits.max_workspace_files,
                ),
                Some(admission) => format!(
                    "python workspace walk reached the {}-file cap ({PYTHON_MAX_WORKSPACE_FILES_ENV}); {refused_may_reach} of the {} discovered .py file(s) that may reach the diff (naming what it changes, imported by a test or changed file that does, a conftest.py, or a package __init__.py above a changed file) were not analyzed, and {} that name nothing it changes were skipped; changed .py files are kept past this cap.",
                    walk_limits.max_workspace_files,
                    admission.reaching,
                    admission.refused_unreached,
                ),
            };
            limitations.push(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::DiffScopeOversized,
                    AnalysisStage::LanguageAdapter,
                    AnalysisRecovery::new(
                        AnalysisRecoveryKind::IncreaseConfiguredLimit,
                        "Raise RIPR_PYTHON_MAX_WORKSPACE_FILES, then re-run the analysis.",
                    )?,
                )
                .with_affected_items(
                    u64::try_from(refused_may_reach)
                        .map_err(|err| format!("refused file count overflows u64: {err}"))?,
                )?
                .with_detail(detail)?,
            );
        }

        // Read-bound disclosures: named limitations for the files the read
        // caps refuse, bounded per run (#5022). The disclosure is a
        // stable-sorted sample of refused paths; refusals beyond the sample
        // fold into one summary entry carrying the true refused count, and
        // its detail states why the full per-file list is not materialized.
        // Fail-closed behavior is unchanged: every refused file is still
        // refused; only the disclosure is sampled. The recovery names the
        // env knobs so operators can raise the bounds.
        limitations.extend(bounded_read_limit_limitations(
            "python",
            workspace_read
                .limits
                .iter()
                .map(|(file, err)| (normalized_path(file), err.reason()))
                .collect(),
            &changed_paths,
            "Raise RIPR_PYTHON_MAX_FILE_READ_BYTES and/or RIPR_PYTHON_MAX_WORKSPACE_READ_BYTES, then re-run the analysis.",
        )?);

        limitations.extend(workspace_read.read_failure_limitations(&changed_paths)?);
        let skipped_files = workspace_read.io_failures.len();

        // Excluded subtrees and generated files are skipped before admission
        // and counting (#3672); the pipeline owns their skipped-scope disclosure.
        let python_changed_files = changed_files
            .iter()
            .filter(|changed| {
                matches!(route(&changed.path), Some(LanguageId::Python))
                    && !is_detectable_generated_python_path(&changed.path)
                    && !crate::config::path_matches_preview_excluded_patterns(
                        &python_config.excluded_file_patterns,
                        &changed.path,
                    )
                    && (!(is_detectable_excluded_python_path(&changed.path)
                        || crate::config::is_python_non_product_path(&changed.path))
                        || crate::config::is_declared_handwritten_python_path(
                            &python_config.handwritten_files,
                            &changed.path,
                        ))
            })
            .collect::<Vec<_>>();
        // The workspace walk cannot discover a missing NEW-side path. Reuse
        // source admission before counting or classifying it (#5110); genuine
        // deletions are already omitted by the diff parser.
        let absent_changed_files = changed_source_files_absent_from_worktree(
            &options.root,
            python_changed_files
                .iter()
                .map(|changed| changed.path.as_path()),
        );
        limitations.extend(limitations_for_absent_changed_files(
            &options.root,
            &absent_changed_files,
        )?);
        let absent_changed_paths = absent_changed_files
            .iter()
            .map(|path| normalized_path(path))
            .collect::<BTreeSet<_>>();

        // Module-value reads (#9423) need what the rest of the workspace can
        // do to a changed module's attributes, and which tests the diff also
        // edits. Both are filled once per changed file, before classification.
        let workspace_incomplete = refused_files > 0
            || !workspace_read.limits.is_empty()
            || !workspace_read.io_failures.is_empty();
        // This physical-only capability cannot establish the complete HEAD
        // import environment for committed-history or materialized subjects.
        // Explicit diff input is the pipeline's live-source view.
        if options.diff_file.is_some()
            && all_owners.iter().any(|owner| {
                owner.name == "__bool__"
                    && python_changed_files
                        .iter()
                        .any(|changed| changed.path == owner.file)
            })
        {
            dunder_truthiness::bind_workspace_observer(
                &options.root,
                &mut all_owners,
                &workspace_read.sources,
                workspace_incomplete,
            );
        }
        let foreign_index = module_value::ForeignIndex::build_with_prior(
            workspace_read
                .sources
                .iter()
                .map(|(file, source)| (file.as_path(), source.as_str())),
            workspace_incomplete,
            &foreign_prior_by_file,
        );
        // Bytecode CPython never checks against its source, or an import path
        // a test configuration adds, can run code other than what is read
        // here (#9226). Read once, only when a file changed.
        let unchecked_bytecode = !python_changed_files.is_empty()
            && module_value::unchecked_bytecode(
                &options.root,
                workspace_read.sources.keys().map(|file| file.as_path()),
            );
        let configured_import_path = !python_changed_files.is_empty()
            && module_value::import_path_configured(
                &options.root,
                workspace_read.sources.keys().map(|file| file.as_path()),
            );
        let shadowed_import = unchecked_bytecode || configured_import_path;
        let extension_names = if python_changed_files.is_empty() {
            Some(BTreeSet::new())
        } else {
            module_value::extension_names(
                &options.root,
                workspace_read.sources.keys().map(|file| file.as_path()),
            )
        };
        // pytest's prepend mode can put any ancestor of a test file on
        // `sys.path`, including one with no source of its own.
        let import_roots: BTreeSet<&Path> = workspace_read
            .sources
            .keys()
            .flat_map(|file| file.ancestors().skip(1))
            .collect();
        let compiled_package_shadow_probe =
            std::cell::RefCell::new(module_value::CompiledPackageShadowProbe::default());
        let import_path_admission = if !workspace_incomplete && !unchecked_bytecode {
            import_identity::import_path_admission(
                &options.root,
                &import_roots,
                configured_import_path,
            )
        } else {
            import_identity::ImportPathAdmission::Refused
        };
        // A canonical `import pytest` can load a local module or package.
        // The exception-class reading needs the real framework's semantics;
        // keep this per-run fact separate from other module-value credit.
        let pytest_import_unshadowed = import_path_admission.admitted()
            && import_identity::external_module_unshadowed(
                &options.root,
                &import_roots,
                extension_names.as_ref(),
                Path::new("pytest.py"),
            );
        let import_shadow_for = |file: &Path| {
            shadowed_import
                || module_value::extension_beside(&options.root, file)
                || module_value::compiled_package_shadow(
                    &mut compiled_package_shadow_probe.borrow_mut(),
                    &options.root,
                    &import_roots,
                    file,
                )
                || extension_names
                    .as_ref()
                    .is_none_or(|names| module_value::shadowed_by_extension(names, file))
        };
        let foreign_of = |file: &Path| {
            let mut foreign = foreign_index.excluding(file);
            if import_shadow_for(file) {
                foreign.mark_compiled_shadow();
            }
            foreign
        };
        let mut unshadowed_modules = BTreeSet::new();
        // Files whose only dynamic writer is environment-only `monkeypatch`
        // use, read once and only when some changed line names `environ`
        // (`environment_default.rs`, #13723).
        let environment_inert: Option<BTreeSet<&Path>> = python_changed_files
            .iter()
            .any(|changed| {
                changed
                    .added_lines
                    .iter()
                    .any(|added| added.text.contains("environ"))
            })
            .then(|| {
                workspace_read
                    .sources
                    .iter()
                    .filter(|(_, source)| environment_default::environment_only_monkeypatch(source))
                    .map(|(file, _)| file.as_path())
                    .collect()
            });
        let library_use = std::cell::OnceCell::new();
        for changed in &python_changed_files {
            let mut foreign = foreign_index.excluding(&changed.path);
            let module_import_unshadowed = import_identity::module_import_unshadowed(
                &options.root,
                &changed.path,
                &workspace_read.sources,
                import_identity::ImportShadowRoots {
                    probe: &mut compiled_package_shadow_probe.borrow_mut(),
                    import_roots: &import_roots,
                    extension_names: extension_names.as_ref(),
                },
                import_path_admission,
                &foreign,
            );
            if module_import_unshadowed {
                unshadowed_modules.insert(changed.path.clone());
            }
            // Keep the legacy refusal on the shared owner. Only the
            // bounded readings receive the separate positive import fact.
            if import_shadow_for(&changed.path) {
                foreign.mark_compiled_shadow();
            }
            if let Some(inert) = &environment_inert
                && changed
                    .added_lines
                    .iter()
                    .any(|added| added.text.contains("environ"))
            {
                let mut view = foreign_index
                    .excluding_with_inert_writers(&changed.path, |file| inert.contains(file));
                if import_shadow_for(&changed.path) {
                    view.mark_compiled_shadow();
                }
                foreign.set_environment_view(view);
            }
            // A sole top-level line replacement may be a module constant a
            // sibling module reads through a relative import of one of its
            // readers (#9619); each such module gets its own write view.
            if let ([added], [_]) = (
                changed.added_lines.as_slice(),
                changed.removed_lines.as_slice(),
            ) && added
                .text
                .chars()
                .next()
                .is_some_and(|first| first.is_alphabetic() || first == '_')
            {
                foreign.set_forwarders(
                    module_value::forwarder_candidates(
                        &changed.path,
                        workspace_read
                            .sources
                            .iter()
                            .map(|(file, source)| (file.as_path(), source.as_str())),
                        |file| workspace_read.sources.contains_key(file),
                    )
                    .into_iter()
                    .map(|(file, source)| module_value::ForwarderModule {
                        file: file.to_path_buf(),
                        source: source.to_string(),
                        foreign: foreign_of(file),
                    })
                    .collect(),
                );
            }
            conditional_defs::retain_workspace_certain(&mut all_owners, &changed.path, &foreign);
            returned_function::mark_returned_functions(
                &mut all_owners,
                &changed.path,
                &workspace_read.sources,
                &|file, name| foreign_of(file).may_rebind(name, file),
                &library_use,
            );
            for owner in all_owners
                .iter_mut()
                .filter(|owner| owner.is_module_owner() && owner.file == changed.path)
            {
                owner.foreign_writes = foreign.clone();
            }
        }
        other_uses::test_files::mark_test_file_reach(
            &mut all_owners,
            &python_changed_files,
            &workspace_read.sources,
            &all_tests,
        );
        other_uses::mark_other_uses(
            &mut all_owners,
            python_changed_files.iter().copied(),
            &workspace_read.sources,
            &all_tests,
        );
        method_default::mark_method_uses_elsewhere(
            &mut all_owners,
            python_changed_files.iter().map(|changed| {
                (
                    changed.path.as_path(),
                    changed.added_lines.iter().map(|added| added.line).collect(),
                )
            }),
            &workspace_read.sources,
        );
        let glob_doctests = std::cell::OnceCell::new();
        let typing_shadowed =
            type_checking_block::workspace_may_shadow_typing(workspace_read.sources.keys());
        unpassed_keyword::mark_unpassed_keywords(
            &mut all_owners,
            python_changed_files
                .iter()
                .map(|changed| changed.path.as_path()),
            &workspace_read.sources,
        );
        for changed in &python_changed_files {
            if typing_shadowed {
                conditional_defs::withdraw_decided_by_a_shadowed_typing(
                    &mut all_owners,
                    &changed.path,
                );
            }
            conditional_defs::mark_tests_that_may_be_skipped(
                &mut all_tests,
                &all_owners,
                &changed.path,
                &workspace_read.sources,
                &fixture_side_by_file,
                unreadable_conftest,
            );
        }
        // Doctest examples (RIPR-SPEC-0238 rule 26) are tests that live in a
        // changed owner file; they need the file's old source to prove the
        // example held before the edit.
        for changed in &python_changed_files {
            if is_test_file(&changed.path)
                || absent_changed_paths.contains(&normalized_path(&changed.path))
            {
                continue;
            }
            let Some(new_source) = workspace_read.sources.get(&changed.path) else {
                continue;
            };
            let Some(old_source) = reconstruct_old_source(new_source, changed) else {
                continue;
            };
            all_tests.extend(doctest_tests::doctest_tests(
                &changed.path,
                new_source,
                &old_source,
                &options.root,
            ));
            let glob_doctests =
                glob_doctests.get_or_init(|| doctest_tests::GlobDoctests::collect(&options.root));
            all_tests.extend(glob_doctests.tests_for(&changed.path, new_source));
        }
        doctest_tests::mark_examples_run_elsewhere(
            &mut all_owners,
            &all_tests,
            &workspace_read.sources,
            &python_changed_files
                .iter()
                .map(|changed| changed.path.as_path())
                .collect::<Vec<_>>(),
            &options.root,
        );
        generated_machine::attach_generated_machine_reach(
            &mut all_owners,
            &generated_machines_by_file,
            &python_changed_files
                .iter()
                .map(|changed| changed.path.clone())
                .collect(),
        );
        handed_object::mark_calls_on_values(
            &mut all_owners,
            &workspace_read.sources,
            &python_changed_files
                .iter()
                .map(|changed| changed.path.as_path())
                .collect::<Vec<_>>(),
        );
        for test in &mut all_tests {
            // A doctest example's file is where its prompt is written (a
            // docstring prompt sits in the changed module itself), not an
            // edited test, so it never takes the edited-test path.
            if !test.doctest_example
                && python_changed_files.iter().any(|changed| {
                    changed.path == test.file || changed.path == test.collected_file()
                })
            {
                test.constant_rebinding.edited_in_diff = true;
            }
        }

        let changed_test_files: BTreeSet<PathBuf> = python_changed_files
            .iter()
            .filter(|changed| !changed.added_lines.is_empty() || !changed.removed_lines.is_empty())
            .map(|changed| changed.path.clone())
            .collect();
        let annotation_tests = annotation_reads::target_tests(
            &all_tests,
            &all_owners,
            &workspace_read.sources,
            &unshadowed_modules,
            || {
                // A workspace module (including the edited one) can replace
                // the helper without replacing the annotated function.
                let typing = Path::new("typing.py");
                import_identity::external_module_unshadowed(
                    &options.root,
                    &import_roots,
                    extension_names.as_ref(),
                    typing,
                ) && !foreign_index
                    .excluding(typing)
                    .may_rebind("get_type_hints", typing)
            },
        );
        let entry_tests = if options.diff_file.is_some()
            && crate::analysis::committed_source::current_overlay().is_none()
            && import_path_admission.admitted()
            && all_tests
                .iter()
                .any(|test| test.body_text.contains("run_module"))
            && ["runpy.py", "io.py", "contextlib.py", "unittest.py"]
                .iter()
                .all(|module| {
                    import_identity::external_module_unshadowed_with(
                        &options.root,
                        import_identity::ImportShadowRoots {
                            probe: &mut compiled_package_shadow_probe.borrow_mut(),
                            import_roots: &import_roots,
                            extension_names: extension_names.as_ref(),
                        },
                        Path::new(module),
                    )
                }) {
            module_entry::target_tests(
                &all_tests,
                &workspace_read.sources,
                &unshadowed_modules,
                &foreign_index,
            )
        } else {
            BTreeMap::new()
        };
        let doctest_prompts: BTreeSet<(PathBuf, usize)> = all_tests
            .iter()
            .filter(|test| test.doctest_example)
            .map(|test| (test.file.clone(), test.line))
            .collect();
        let mut findings: Vec<Finding> = Vec::new();
        let mut candidate_line_count = 0;
        let mut value_origins = crate::value_origins::ValueOrigins::default();
        let mut related_memo = related_tests::RelatedCandidateMemo::default();
        related_memo.read_caller_reach(caller_reach::CallerReachIndex::new(
            &workspace_read.sources,
            &all_tests,
        ));
        let mut changed_count: usize = 0;
        // #18053: changed test files, and whether any other routed Python
        // file changed (production, absent, or excluded/generated before this
        // loop). Only an all-test change is named as evidence only.
        let mut evidence_only_files: Vec<String> = Vec::new();
        let mut benchmark_files: usize = 0;
        related_memo.tell_projects_apart_below(&options.root);
        let mut example_files: usize = 0;
        let mut examples = example_files::ExampleFiles::new(&options.root, &workspace_read.sources);
        let every_source_read = refused_files == 0
            && workspace_read.limits.is_empty()
            && workspace_read.io_failures.is_empty();
        let mut any_non_evidence_file = python_changed_files.len()
            < changed_files
                .iter()
                .filter(|changed| matches!(route(&changed.path), Some(LanguageId::Python)))
                .count();
        // Every line the diff removes, for a changed fixed text (#21345).
        let removed_texts: Vec<&str> = changed_files
            .iter()
            .flat_map(|changed| &changed.removed_lines)
            .map(|removed| removed.text.as_str())
            .collect();
        let file_literals = distinct_text::FileLiterals::default();
        let production_changes = python_changed_files
            .iter()
            .filter(|changed| !is_test_file(&changed.path))
            .count();
        let prior_length_writes = boundary::PreviousLength::earlier_writes(
            &python_changed_files,
            &workspace_read.sources,
        );
        let unnamed_uses = new_error_test::UnnamedUses::default();
        let workspace_sources_scope = std::sync::Arc::new(workspace_read.sources.clone());
        let _classify_relation_scope =
            related_tests::push_classify_relation_scope(Some(workspace_sources_scope));
        for changed in python_changed_files {
            if absent_changed_paths.contains(&normalized_path(&changed.path)) {
                any_non_evidence_file = true;
                continue;
            }
            changed_count += 1;
            let file_start = findings.len();
            let identity_context = workspace_read
                .sources
                .get(&changed.path)
                .and_then(|source| PythonIdentityContext::new(source));
            let benchmark = !is_test_file(&changed.path)
                && asv_benchmarks::is_declared_benchmark(&options.root, &changed.path);
            // #21428: demo code that no test uses.
            let example = !benchmark
                && !is_test_file(&changed.path)
                && every_source_read
                && examples.is_untested_example(&changed.path);
            if benchmark || example || is_test_file(&changed.path) {
                benchmark_files += usize::from(benchmark);
                example_files += usize::from(example);
                evidence_only_files.push(changed.path.to_string_lossy().replace('\\', "/"));
                continue;
            }
            any_non_evidence_file = true;
            let file_owners = workspace::owners_around(&changed.path, &all_owners);
            let new_docstring_ranges = docstring_ranges_by_file
                .get(&changed.path)
                .map(Vec::as_slice)
                .unwrap_or_default();
            // The old-source reconstruction reuses the once-read capped
            // workspace source. A fresh read here would defeat the walk
            // bounds above; a capped-out file degrades to empty ranges,
            // exactly the pre-existing unreadable-file path, and the file
            // itself is already named in the limitation set.
            let old_source = workspace_read
                .sources
                .get(&changed.path)
                .and_then(|source| reconstruct_old_source(source, changed));
            // Lines inside a multi-line string are string content, not
            // statements; an unreadable or unlexable file is treated as all
            // string so the trailing-comment guard fails closed (#10706).
            let string_line_ranges = workspace_read
                .sources
                .get(&changed.path)
                .and_then(|source| no_behavior::multi_line_string_line_ranges(source));
            // Every removed line of a replacement block shares the new-side
            // line where the added run starts, so matching on that coordinate
            // alone finds an old line only for the run's first added line
            // (#7556, #7524 for TypeScript). Every old-line reader below takes
            // it from one pairing: by position in an even block, by content in
            // an uneven one, by coordinate where a removed line interrupts the
            // run. An added run that holds no code (comments, blank lines,
            // imports) replaced nothing: the code it stands on was deleted,
            // and reading the pair as an edit reported the comment text as the
            // changed behavior (#15913). Its lines pair with nothing, so the
            // removed line keeps its own base-side record.
            let (mut old_docstring_ranges, old_import_ranges, old_owners) = old_source
                .as_deref()
                .map(|source| {
                    let old_facts = extract_source_facts(&changed.path, source);
                    (
                        old_facts.docstring_line_ranges,
                        old_facts.import_line_ranges,
                        old_facts.owners,
                    )
                })
                .unwrap_or_default();
            // Quotes around code that ran before are an edit of that code.
            let sources = workspace_read
                .sources
                .get(&changed.path)
                .zip(old_source.as_deref());
            let new_docstring_ranges = match sources {
                Some((source, old_source)) => {
                    let (new, old) = swallowed_code::strings_over_strings(
                        (new_docstring_ranges, source),
                        (&old_docstring_ranges, old_source),
                        changed,
                    );
                    old_docstring_ranges = old;
                    new
                }
                _ => new_docstring_ranges.to_vec(),
            };
            // An `__all__` edit that only lists more names is as quiet as a
            // docstring on both sides (#20256).
            let (mut new_export_ranges, mut old_export_ranges) = export_list::quiet_export_lines(
                &changed.path,
                workspace_read
                    .sources
                    .get(&changed.path)
                    .map(String::as_str),
                old_source.as_deref(),
            );
            // Align whole headers as before so an adjacent body deletion
            // keeps its own base record when a test reads an annotation.
            let headers = header_annotations::annotation_only_header_lines(
                &changed.path,
                workspace_read
                    .sources
                    .get(&changed.path)
                    .map(String::as_str),
                old_source.as_deref(),
                annotation_tests.get(&changed.path),
            );
            new_export_ranges.extend(headers.new);
            old_export_ranges.extend(headers.old);
            // And so is a line that only gains or loses the comma after an
            // element (#21212).
            let mut counterparts = changed.aligned_counterparts();
            let old_identity = old_source.as_deref().and_then(PythonIdentityContext::new);
            let brackets = BracketEvidence::of(&workspace_read, &changed.path, &old_source);
            let mut separators = workspace_read
                .sources
                .get(&changed.path)
                .map(|source| {
                    crate::analysis::diff::separator_only_lines(
                        changed,
                        source,
                        crate::domain::LanguageId::Python,
                    )
                })
                .unwrap_or_default();
            let mut literal_edits = multiline_separator::refine(
                changed,
                &mut counterparts,
                identity_context.as_ref(),
                old_identity.as_ref(),
                &brackets,
                &mut separators,
            );
            for (added, removed) in separators {
                new_export_ranges.push(added..=added);
                old_export_ranges.push(removed..=removed);
            }
            let (new_export_ranges, old_export_ranges) = (new_export_ranges, old_export_ranges);
            let new_docstring_ranges = [&new_docstring_ranges[..], &new_export_ranges].concat();
            let new_docstring_ranges = new_docstring_ranges.as_slice();
            old_docstring_ranges.extend(old_export_ranges.iter().cloned());
            let old_docstring_ranges = old_docstring_ranges;
            let import_ranges = import_ranges_by_file
                .get(&changed.path)
                .map(Vec::as_slice)
                .unwrap_or_default();
            // A quiet export line carries no rewrite, as an import does not.
            let added_quiet = [import_ranges, &new_export_ranges].concat();
            let removed_quiet = [&old_import_ranges[..], &old_export_ranges].concat();
            no_behavior::unpair_runs_without_code(
                changed,
                string_line_ranges.as_deref(),
                no_behavior::ImportLines {
                    added: &added_quiet,
                    removed: &removed_quiet,
                },
                &mut counterparts,
            );
            // Code that a quiet export line stands on was deleted, not
            // edited, so it keeps its own base-side record (#20256).
            counterparts.retain(|added, removed| {
                line_is_in_ranges(*added, &new_export_ranges)
                    == line_is_in_ranges(removed.line, &old_export_ranges)
            });
            // So was code whose place a docstring takes (#21458): the docstring is
            // no edit of it, and naming it as the changed behavior is wrong.
            counterparts.retain(|added, removed| {
                !line_is_in_ranges(*added, new_docstring_ranges)
                    || line_is_in_ranges(removed.line, &old_docstring_ranges)
            });
            let counterparts = counterparts;
            // #20251: a private name renamed throughout this file.
            let renamed_lines = private_rename::private_rename_lines(
                &options.root,
                changed,
                &counterparts,
                &workspace_read,
                old_source.as_deref(),
            );
            let inserted_guards = boundary::inserted_guard::inserted_guard_lines(
                workspace_read
                    .sources
                    .get(&changed.path)
                    .map(String::as_str),
                changed,
                &counterparts,
                old_source.as_deref(),
            );
            let wrapped_guards = inserted_guards.wrapped;
            let inserted_guards = inserted_guards.whole;
            let whole_match_arms = match_alternatives::whole_arm_edits(
                &changed.path,
                workspace_read
                    .sources
                    .get(&changed.path)
                    .map(String::as_str),
                &changed.added_lines,
                changed.removed_lines.len(),
                |line| counterparts.contains_key(&line),
            );
            // Never mint an ID from a fragment without source-verified string
            // boundaries. Paired deletions do not become deleted findings.
            let paired_old: BTreeSet<usize> = counterparts.values().map(|line| line.line).collect();
            let valid_new = identity_context.as_ref().is_some_and(|context| {
                changed
                    .added_lines
                    .iter()
                    .all(|line| context.normalize_line(line.line, &line.text).is_some())
            });
            let valid_old = changed
                .removed_lines
                .iter()
                .filter(|line| !paired_old.contains(&line.line))
                .all(|line| {
                    old_identity.as_ref().is_some_and(|context| {
                        context.normalize_line(line.line, &line.text).is_some()
                    })
                });
            if !valid_new || !valid_old {
                // Missing/read-failed files already have their own disclosure.
                if workspace_read.sources.contains_key(&changed.path)
                    && !parse_failure_paths.contains(&normalized_path(&changed.path))
                {
                    limitations.push(identity_context_limitation(&changed.path)?);
                }
                continue;
            }
            let compound_loop_owners = workspace_read
                .sources
                .get(&changed.path)
                .map(|source| {
                    range_activation::compound_loop_owners(
                        changed,
                        source,
                        &all_owners,
                        old_source.as_deref(),
                        &old_owners,
                    )
                })
                .unwrap_or_default();
            // The paired old line gets the same test against the
            // reconstructed old source, so a delimiter edit that turns old
            // string content into code is not read as a spacing edit.
            let old_string_line_ranges = old_source
                .as_deref()
                .and_then(no_behavior::multi_line_string_line_ranges);
            // The two multiline-string readers lex the file again, so they
            // are asked only about a line one of these ranges holds.
            let near_multiline_string = |added: usize, removed: Option<usize>| {
                string_line_ranges
                    .as_deref()
                    .is_some_and(|ranges| line_is_in_ranges(added, ranges))
                    || removed
                        .zip(old_string_line_ranges.as_deref())
                        .is_some_and(|(line, ranges)| line_is_in_ranges(line, ranges))
            };
            // #14156: the body of `if TYPE_CHECKING:` never runs, on either
            // side of the diff, and no call runs an `@overload` stub (#21265).
            let typing_shadowed =
                type_checking_block::workspace_may_shadow_typing(workspace_read.sources.keys());
            let type_checking_ranges = workspace_read
                .sources
                .get(&changed.path)
                .filter(|_| !typing_shadowed)
                .map(|source| {
                    let mut ranges =
                        type_checking_block::type_checking_only_line_ranges(&changed.path, source);
                    ranges.extend(overload_stub::overload_stub_line_ranges(
                        &changed.path,
                        source,
                    ));
                    ranges
                })
                .unwrap_or_default();
            let old_type_checking_ranges = old_source
                .as_deref()
                .filter(|_| !typing_shadowed)
                .map(|source| {
                    let mut ranges =
                        type_checking_block::type_checking_only_line_ranges(&changed.path, source);
                    ranges.extend(overload_stub::overload_stub_line_ranges(
                        &changed.path,
                        source,
                    ));
                    ranges
                })
                .unwrap_or_default();
            // A statement that only gains, drops or retypes a `typing.cast`
            // runs as it did, so no test can notice the edit (#21934).
            let cast_only = workspace_read
                .sources
                .get(&changed.path)
                .filter(|_| !typing_shadowed)
                .map(|source| {
                    cast_only::cast_only_lines(
                        &changed.path,
                        (source, old_source.as_deref()),
                        (&changed.added_lines, &changed.removed_lines),
                        &counterparts,
                    )
                })
                .unwrap_or_default();
            // Type-only literals never override the run's normal coverage.
            literal_edits
                .added
                .retain(|line, _| !line_is_in_ranges(*line, &type_checking_ranges));
            literal_edits
                .removed
                .retain(|line, _| !line_is_in_ranges(*line, &old_type_checking_ranges));
            let entry = entry_tests.get(&changed.path).and_then(|tests| {
                let source = workspace_read.sources.get(&changed.path)?;
                Some((module_entry::entry_lines(&changed.path, source)?, tests))
            });
            // An import line that replaces an import line re-points a name
            // (`from a import x` -> `from b import x`, or `old as x,` inside a
            // parenthesized import), so it is behavior of its own; any other
            // added import line is not.
            let is_added_import = |added: &crate::analysis::diff::ChangedLine| {
                line_is_in_ranges(added.line, import_ranges)
                    && counterparts.get(&added.line).is_none_or(|removed| {
                        (!line_is_in_ranges(removed.line, &old_import_ranges)
                            && !is_python_import_line(&removed.text))
                            // #14157: the old import line with more names
                            // is an added import in place.
                            || old_source.as_deref().is_some_and(|old_source| {
                                import_adds_binding::import_line_only_adds_bindings(
                                    &removed.text,
                                    &added.text,
                                    old_source,
                                )
                            })
                    })
            };
            // Pairing may have changed since the token lookup. A real
            // comment cannot inherit the data marker of a deleted string.
            let old_literal_edit = |line| {
                counterparts
                    .get(&line)
                    .and_then(|old| literal_edits.removed.get(&old.line))
                    .copied()
            };
            let covered = python_quiet_lines_covered_by_run(&changed.added_lines, |added| {
                // A restored literal edit must not subsume an adjacent bracket.
                literal_edits.added.contains_key(&added.line)
                    || old_literal_edit(added.line).is_some()
                    || line_is_in_ranges(added.line, new_docstring_ranges)
                    // A block line counts as quiet only when the line it
                    // replaced did not run either; runtime code moved into a
                    // block goes to the classifier, which keeps its probe.
                    || (line_is_in_ranges(added.line, &type_checking_ranges)
                        && counterparts.get(&added.line).is_none_or(|removed| {
                            line_is_in_ranges(removed.line, &old_type_checking_ranges)
                                || line_is_in_ranges(removed.line, &old_docstring_ranges)
                                || line_is_in_ranges(removed.line, &old_import_ranges)
                                || is_python_import_line(&removed.text)
                                || brackets.old_quiet(&removed.text, removed.line)
                                || is_python_structural_line(&removed.text)
                        }))
                    || is_added_import(added)
                    || brackets.new_quiet(&added.text, added.line)
                    || is_python_structural_line(&added.text)
                    // A decorator that opens a newly added function is part of
                    // its definition; the function's own lines carry the change.
                    // A decorator that replaces an old line is an edit and keeps
                    // its probe (#9756).
                    || (!counterparts.contains_key(&added.line)
                        && opens_added_definition(&changed.added_lines, added))
            });
            // One slot per added line: the results below keep each line's context.
            let raised_literals = vec![std::cell::OnceCell::new(); changed.added_lines.len()];
            let mut additions = Vec::new();
            let mut required_texts = BTreeMap::new();
            // Header span per owner, computed once per changed file.
            let mut header_spans: BTreeMap<usize, Option<(usize, usize)>> = BTreeMap::new();
            for (added_index, added) in changed.added_lines.iter().enumerate() {
                // Pair the replaced old line so the classifier can credit the
                // changed-sink token on the DELTA only.
                let old_line = counterparts.get(&added.line).copied();
                // Git pairs a rewritten block line by line, so a comment, a
                // lone bracket or an import that lands where old code stood is
                // not the carrier of that code's change: the behavioral lines of
                // the same added run are (#4216 for Rust). An added import is
                // not a behavior probe of its own either (the Rust adapter
                // ignores `use` lines).
                // A literal row carries its own edit even when
                // another row in the same run changes (#21928).
                let new_edit = literal_edits.added.get(&added.line).copied();
                let old_edit = old_literal_edit(added.line);
                let annotation_readers = headers.readers.get(&added.line);
                if (covered[added_index]
                    && new_edit.is_none()
                    && old_edit.is_none()
                    && annotation_readers.is_none())
                    || is_added_import(added)
                    || renamed_lines.contains(&added.line)
                    || cast_only.added.contains(&added.line)
                {
                    continue;
                }
                // Reflow can pair a parameter with the wrong header fragment.
                // The old value for a reader came from the same key in the AST.
                let old_line_text = old_line
                    .filter(|_| annotation_readers.is_none())
                    .map(|removed| removed.text.as_str());
                // Only a structural, default-carrying or annotated line can
                // matter inside a multi-line header, so other lines skip the
                // span lookup. The span comes before the annotation reading
                // because that reading parses both lines (#20545).
                let header_candidate = is_structural_def_header_text(&added.text)
                    || header_param_line_defaults(&added.text).is_some();
                let annotated_pair =
                    old_line_text.filter(|old| old.contains(':') || added.text.contains(':'));
                let header_around_line = (header_candidate || annotated_pair.is_some())
                    .then(|| {
                        workspace_read
                            .sources
                            .get(&changed.path)
                            .zip(owner_for_changed_line(
                                &changed.path,
                                added.line,
                                file_owners,
                            ))
                    })
                    .flatten()
                    .and_then(|(source, owner)| {
                        let (def_line, header_end) =
                            (*header_spans.entry(owner.start_line).or_insert_with(|| {
                                multi_line_def_header_span(source, owner.start_line)
                            }))?;
                        (def_line..=header_end)
                            .contains(&added.line)
                            .then_some((source, def_line))
                    });
                let in_multi_line_def_header = header_candidate && header_around_line.is_some();
                let annotation_only_def_header_line = header_around_line
                    .zip(annotated_pair)
                    .is_some_and(|((source, def_line), old)| {
                        line_is_direct_header_parameter(source, def_line, added.line)
                            && is_annotation_only_header_line_change(old, &added.text)
                    });
                // `__post_init__` runs only when a generated constructor calls
                // it, which the constructor reading decides for itself.
                let post_init = owner_for_changed_line(&changed.path, added.line, &all_owners)
                    .is_some_and(|owner| owner.name.ends_with("__post_init__"));
                let distinct_text = (!post_init)
                    .then(|| {
                        distinct_text::distinct_text_use(
                            &distinct_text::TextEdit {
                                file: &changed.path,
                                line: added.line,
                                new_line: &added.text,
                                old_line: old_line_text,
                                removed_lines: &removed_texts,
                            },
                            &workspace_read.sources,
                            &all_tests,
                            &file_literals,
                        )
                    })
                    .flatten()
                    .filter(|used| {
                        !distinct_text::stands_in_data_file(&options.root, &changed.path, used)
                    });
                let raised_literal = raised_literals[added_index].get_or_init(|| {
                    if production_changes != 1 || !unshadowed_modules.contains(&changed.path) {
                        return None;
                    }
                    raised_response::raised_literal_edit(
                        &module_value::ModuleEdit {
                            file: &changed.path,
                            line: added.line,
                            line_text: &added.text,
                            old_line_text,
                            new_source: workspace_read.sources.get(&changed.path)?,
                        },
                        owner_for_changed_line(&changed.path, added.line, file_owners)?,
                        &all_owners,
                        &workspace_read.sources,
                    )
                });
                let no_behavior = PythonNoBehaviorContext {
                    distinct_text: None,
                    raised_literal: raised_literal.as_ref(),
                    old_source: old_source.as_deref(),
                    previous_length: boundary::PreviousLength::may_pair(changed, &added.text)
                        .then_some(boundary::PreviousLength {
                            owners: &all_owners,
                            prior: &old_owners,
                            earlier_writes: prior_length_writes.get(&changed.path),
                            line: old_line.map(|old| old.line),
                            source: old_source.as_deref(),
                        }),
                    new_hash_data: new_edit == Some(LiteralEdit::HashText),
                    old_hash_data: old_edit == Some(LiteralEdit::HashText),
                    new_data_comma: new_edit == Some(LiteralEdit::Comma),
                    old_data_comma: old_edit == Some(LiteralEdit::Comma),
                    new_line_in_docstring: annotation_readers.is_none()
                        && line_is_in_ranges(added.line, new_docstring_ranges),
                    new_line_in_multiline_string: string_line_ranges
                        .as_deref()
                        .is_none_or(|ranges| line_is_in_ranges(added.line, ranges))
                        || old_line.is_some_and(|removed| {
                            old_string_line_ranges
                                .as_deref()
                                .is_none_or(|ranges| line_is_in_ranges(removed.line, ranges))
                        }),
                    multiline_string_boundary_abstain: near_multiline_string(
                        added.line,
                        old_line.map(|removed| removed.line),
                    ) && workspace_read
                        .sources
                        .get(&changed.path)
                        .is_some_and(|source| {
                            no_behavior::boundary_readers_abstain_multiline_string(
                                source,
                                added.line,
                                old_source.as_deref(),
                                old_line.map(|removed| removed.line),
                            )
                        }),
                    multiline_string_return_literal_interior: near_multiline_string(
                        added.line,
                        old_line.map(|removed| removed.line),
                    ) && workspace_read
                        .sources
                        .get(&changed.path)
                        .is_some_and(|source| {
                            no_behavior::multiline_string_return_literal_interior(
                                source,
                                added.line,
                                old_source.as_deref(),
                                old_line.map(|removed| removed.line),
                            )
                            .unwrap_or(false)
                        }),
                    old_line_in_docstring: old_line.is_some_and(|removed| {
                        line_is_in_ranges(removed.line, &old_docstring_ranges)
                    }),
                    new_line_type_checking_only: line_is_in_ranges(
                        added.line,
                        &type_checking_ranges,
                    ),
                    old_line_type_checking_only: old_line.is_some_and(|removed| {
                        line_is_in_ranges(removed.line, &old_type_checking_ranges)
                    }),
                    brackets: brackets.line(added.line, old_line.map(|old| old.line)),
                    opens_owner_with_added_body: owner_for_changed_line(
                        &changed.path,
                        added.line,
                        file_owners,
                    )
                    .is_some_and(|owner| {
                        owner.start_line == added.line
                            // An old line naming the owner means its `def`
                            // existed before, even when git pairs the old
                            // header with an unrelated inserted line.
                            && !changed
                                .removed_lines
                                .iter()
                                .any(|removed| mentions_python_name(&removed.text, &owner.name))
                            && changed.added_lines.iter().any(|other| {
                                other.line > owner.start_line
                                    && other.line <= owner.end_line
                                    && !line_is_in_ranges(other.line, new_docstring_ranges)
                                    && !brackets.new_quiet(&other.text, other.line)
                            })
                    }),
                    structural_def_header_line: annotation_readers.is_none()
                        && in_multi_line_def_header
                        && is_structural_def_header_text(&added.text),
                    multi_line_def_header_line: in_multi_line_def_header,
                    annotation_only_def_header_line,
                    // Removed lines carry the new-side line where the removal
                    // sits, so a replacement in place has equal coordinates.
                    sole_line_replacement: matches!(
                        (changed.added_lines.as_slice(), changed.removed_lines.as_slice()),
                        ([added_line], [removed_line]) if added_line.line == removed_line.line
                    ),
                    whole_match_arm: whole_match_arms.get(&added.line).copied(),
                    sole_unpaired_line: changed.added_lines.len() == 1
                        && changed.removed_lines.is_empty(),
                    added_if_arm_all_new: old_line.is_none()
                        && added.text.trim_start().starts_with("if ")
                        && !changed
                            .removed_lines
                            .iter()
                            .any(|removed| added_condition::chooses(&removed.text))
                        && workspace_read
                            .sources
                            .get(&changed.path)
                            .is_some_and(|source| {
                                added_condition::added_if_arm_is_all_new(
                                    source,
                                    added.line,
                                    |line| {
                                        changed.added_lines.iter().any(|other| other.line == line)
                                            && !counterparts.contains_key(&line)
                                    },
                                    |text| {
                                        changed
                                            .removed_lines
                                            .iter()
                                            .any(|removed| removed.text.trim() == text)
                                    },
                                )
                            })
                        && owner_for_changed_line(&changed.path, added.line, &all_owners)
                            .is_some_and(|owner| {
                                added_condition::owner_named_only_in_tests(
                                    owner,
                                    workspace_read
                                        .sources
                                        .iter()
                                        .map(|(file, source)| (file.as_path(), source.as_str())),
                                    &all_tests,
                                )
                            }),
                    inserted_guard: inserted_guards.contains(&added.line),
                    wrapped_guard: wrapped_guards.contains(&added.line),
                    in_added_function: owner_for_changed_line(
                        &changed.path,
                        added.line,
                        file_owners,
                    )
                    .is_some_and(|owner| {
                        let is_def = |text: &str| {
                            let text = text.trim_start();
                            (text.starts_with("def ") || text.starts_with("async def "))
                                && mentions_python_name(text, &owner.name)
                        };
                        changed
                            .added_lines
                            .iter()
                            .filter(|other| (owner.start_line..=added.line).contains(&other.line))
                            .any(|other| is_def(&other.text))
                            // An old `def` of that name means it was there.
                            && !changed
                                .removed_lines
                                .iter()
                                .any(|removed| is_def(&removed.text))
                    }),
                    module_import_unshadowed: unshadowed_modules.contains(&changed.path),
                    pytest_import_unshadowed,
                    annotation_readers: annotation_readers.map_or(&[], Vec::as_slice),
                    entry_test_indices: entry
                        .filter(|(lines, _)| lines.contains(&added.line))
                        .map_or(&[], |(_, tests)| tests.as_slice()),
                    imported_raise_class_sole_site: pytest_import_unshadowed
                        && unshadowed_modules.contains(&changed.path)
                        && added.text.trim_start().starts_with("raise ")
                        && owner_for_changed_line(&changed.path, added.line, file_owners)
                            .is_some_and(|owner| {
                                exception_variant::imported_raise_class_sole_site(
                                    &added.text,
                                    &changed.path,
                                    &owner.imports,
                                    &workspace_read.sources,
                                    |file| {
                                        let foreign = foreign_index.excluding(file);
                                        import_identity::module_import_unshadowed(
                                            &options.root,
                                            file,
                                            &workspace_read.sources,
                                            import_identity::ImportShadowRoots {
                                                probe: &mut compiled_package_shadow_probe
                                                    .borrow_mut(),
                                                import_roots: &import_roots,
                                                extension_names: extension_names.as_ref(),
                                            },
                                            import_path_admission,
                                            &foreign,
                                        )
                                        .then_some(foreign)
                                    },
                                )
                            }),
                    imported_raise_class_distinct: unshadowed_modules.contains(&changed.path)
                        && added.text.trim_start().starts_with("raise ")
                        && owner_for_changed_line(&changed.path, added.line, file_owners)
                            .is_some_and(|owner| {
                                exception_variant::imported_raise_class_distinct(
                                    &added.text,
                                    old_line_text,
                                    &changed.path,
                                    &owner.imports,
                                    &workspace_read.sources,
                                    |file| {
                                        let foreign = foreign_index.excluding(file);
                                        import_identity::module_import_unshadowed(
                                            &options.root,
                                            file,
                                            &workspace_read.sources,
                                            import_identity::ImportShadowRoots {
                                                probe: &mut compiled_package_shadow_probe
                                                    .borrow_mut(),
                                                import_roots: &import_roots,
                                                extension_names: extension_names.as_ref(),
                                            },
                                            import_path_admission,
                                            &foreign,
                                        )
                                        .then_some(foreign)
                                    },
                                )
                            }),
                    loop_edit: owner_for_changed_line(&changed.path, added.line, file_owners)
                        .and_then(|owner| compound_loop_owners.get(&owner.symbol_id()).copied())
                        .unwrap_or_default(),
                    removed_decorator: false,
                    workspace_sources: Some(&workspace_read.sources),
                };
                if let Some(finding) = classify_change_with_value_origins(
                    &changed.path,
                    added.line,
                    &added.text,
                    old_line_text,
                    &all_owners,
                    &all_tests,
                    PythonNoBehaviorContext {
                        distinct_text: distinct_text.as_ref(),
                        ..no_behavior
                    },
                    workspace_read
                        .sources
                        .get(&changed.path)
                        .map(String::as_str),
                    &mut value_origins,
                    Some(&mut related_memo),
                ) {
                    additions.push((finding, no_behavior));
                    if let Some(used) = distinct_text {
                        required_texts.insert(added.line, used);
                    }
                }
            }
            // Physical candidate lines remain counted even when several of
            // them describe one probe. Base deletions don't enter this count.
            candidate_line_count += additions.len();
            let Some(context) = identity_context.as_ref() else {
                continue;
            };
            let statements = wrapped_statement::additions(
                context,
                &brackets,
                &changed.added_lines,
                &counterparts,
            );
            let mut rows = additions.into_iter();
            while let Some((mut finding, no_behavior)) = rows.next() {
                let line = finding.probe.location.line;
                let mut original = finding.probe.clone();
                if let Some(statement) = statements.get(&line)
                    && let Some(used) =
                        wrapped_statement::required_text_line(statement, &finding, rows.as_slice())
                            .and_then(|text| required_texts.get(&text))
                    && let Some(mut joined) = classify_change_with_value_origins(
                        &changed.path,
                        line,
                        statement.joined(),
                        None,
                        &all_owners,
                        &all_tests,
                        PythonNoBehaviorContext {
                            distinct_text: Some(used),
                            ..no_behavior
                        },
                        Some(context.source),
                        &mut value_origins,
                        Some(&mut related_memo),
                    )
                    .filter(|joined| joined.class == ExposureClass::Exposed)
                {
                    original = joined.probe.clone();
                    wrapped_statement::as_one_probe(statement, &mut joined);
                    rows.next();
                    finding = joined;
                } else if let Some(statement) = statements.get(&line)
                    && let Some(owner) = owner_for_changed_line(&changed.path, line, &all_owners)
                    && let Some(joined) = wrapped_statement::group(
                        statement,
                        owner,
                        &finding,
                        &mut rows,
                        &value_origins,
                        |text, origins| {
                            classify_change_with_value_origins(
                                &changed.path,
                                line,
                                text,
                                None,
                                &all_owners,
                                &all_tests,
                                no_behavior,
                                Some(context.source),
                                origins,
                                Some(&mut related_memo),
                            )
                        },
                    )
                {
                    finding = joined;
                }
                if let Some(normalized) = context.normalize(line, &finding.probe.expression) {
                    reidentify_python_finding(&mut finding, &normalized);
                    value_origins.rebind_probe(&original, &finding.probe);
                }
                stamp_related_tests_changed_in_diff(
                    &mut finding,
                    &changed_test_files,
                    &doctest_prompts,
                );
                let index = changed
                    .added_lines
                    .partition_point(|added| added.line < line);
                if let Some(added) = changed.added_lines.get(index)
                    && let Some(owner) = owner_for_changed_line(&changed.path, line, file_owners)
                {
                    new_error_test::place_beside_related_test(
                        &mut finding,
                        &new_error_test::ChangedRaise {
                            line,
                            text: &added.text,
                            old_text: counterparts.get(&line).map(|removed| removed.text.as_str()),
                            changed: changed_files,
                            owner,
                            tests: &all_tests,
                            sources: &workspace_read.sources,
                            root: &options.root,
                            unnamed_uses: &unnamed_uses,
                            workspace_incomplete,
                        },
                    );
                }
                publish_production_finding(&mut findings, finding);
            }
            classify::number_colliding_candidates(
                &mut findings[file_start..],
                &mut value_origins,
                identity_context.as_ref(),
            );
            // A deleted behavior line no added line pairs with is kept as
            // base-side evidence on its owner, as the Rust adapter keeps it
            // (#7587, RIPR-SPEC-0156).
            let deleted = deleted_lines::deleted_line_findings_with_value_origins(
                changed,
                &counterparts,
                &deleted_lines::OldSideRanges {
                    docstrings: &old_docstring_ranges,
                    imports: &old_import_ranges,
                    type_checking_only: &old_type_checking_ranges,
                    cast_only: &cast_only.removed,
                    literal_edits: &literal_edits.removed,
                    brackets: brackets.old_ranges_for_deleted(),
                    source: old_source.as_deref(),
                },
                workspace_read
                    .sources
                    .get(&changed.path)
                    .map(String::as_str),
                &all_owners,
                &compound_loop_owners,
                &all_tests,
                &findings,
                &mut value_origins,
                &mut related_memo,
            );
            for mut finding in deleted {
                stamp_related_tests_changed_in_diff(
                    &mut finding,
                    &changed_test_files,
                    &doctest_prompts,
                );
                publish_production_finding(&mut findings, finding);
            }
            // #21333: a line the diff only re-indented is not the change.
            if let (Some(new_source), Some(old_source)) = (
                workspace_read.sources.get(&changed.path),
                old_source.as_deref(),
            ) {
                reindented_lines::drop_reindented_line_findings(
                    changed,
                    new_source,
                    old_source,
                    &counterparts,
                    &mut findings,
                    file_start,
                );
            }
        }
        new_function_test::place_each(
            &mut findings,
            &new_function_test::Run {
                changed: changed_files,
                owners: &all_owners,
                tests: &all_tests,
                sources: &workspace_read.sources,
                root: &options.root,
                unnamed_uses: &unnamed_uses,
                workspace_incomplete,
            },
        );
        // Resolve related pytest routes while the original test identities
        // are still available, including on findings without a repair.
        verify_interpreter::apply_at(&options.root, &mut findings, &all_tests);
        // A project without tests has none to inspect: ask for a first one.
        if all_tests.is_empty()
            && refused_files == 0
            && workspace_read.limits.is_empty()
            && workspace_read.io_failures.is_empty()
            && parse_failure_paths.is_empty()
            && !workspace_files.iter().any(|file| is_test_file(file))
            && super::first_test::python_workspace_admits_no_tests_message(
                &walk_stats,
                &python_config.excluded_file_patterns,
                workspace_read.sources.values().map(String::as_str),
                &options.root,
            )
        {
            super::first_test::ask_for_first_test(
                &mut findings,
                &super::first_test::FirstTestWording {
                    missing_prefix: classify::NO_PYTHON_TEST_REFERENCE_PREFIX,
                    inspect: "check the existing tests for a call ripr does not trace, and if none runs it, ",
                    no_tests: crate::domain::NO_PYTHON_TESTS,
                },
            );
        }
        // Freeing the run's facts takes ~0.3 s on one thread for a large
        // workspace (#10914: pandas, ~23k tests). Nothing in the result
        // borrows them, so they are freed off the result path (`teardown`).
        drop(related_memo);
        drop(foreign_index);
        drop(import_roots);
        limitations.extend(super::unparsed_test_files::limitation_for_unparsed_tests(
            &unparsed_tests,
            &findings,
            |path| workspace_read.sources.get(path).map(String::as_str),
        )?);
        let consumed_sources = workspace_read.consumed;
        let facts = (
            all_tests,
            all_owners,
            workspace_read.sources,
            foreign_prior_by_file,
            fixture_defs_by_file,
            fixture_side_by_file,
            helper_modules_by_file,
            docstring_ranges_by_file,
            import_ranges_by_file,
            star_facts_by_file,
            derived_bindings_by_file,
        );
        teardown::free_in_background(facts);
        if !any_non_evidence_file {
            let tests = evidence_only_files.len() - benchmark_files - example_files;
            let kinds: Vec<String> = [
                ("test", tests),
                ("benchmark", benchmark_files),
                ("example", example_files),
            ]
            .iter()
            .filter(|(_, count)| *count > 0)
            .map(|(kind, count)| format!("{kind}: {count}"))
            .collect();
            let (every_file_is, files_are) = match (benchmark_files, example_files) {
                (0, 0) => ("is a test file", "are test files"),
                (_, 0) => ("is a test or benchmark file", "are test or benchmark files"),
                (0, _) => ("is a test or example file", "are test or example files"),
                _ => (
                    "is a test, benchmark or example file",
                    "are test, benchmark or example files",
                ),
            };
            limitations.extend(crate::analysis::evidence_only::evidence_only_limitation(
                &crate::analysis::evidence_only::EvidenceOnlyWording {
                    language: "Python",
                    every_file_is,
                    files_are,
                },
                &evidence_only_files,
                &kinds,
            )?);
        }
        Ok(LanguageDiffResult {
            value_origins,
            findings,
            harness_projections: Vec::new(),
            changed_files: changed_count,
            candidate_line_count,
            changed_files_by_language: Vec::new(),
            partial_scope: None,
            skipped_files,
            limitations,
            rust_diagnostic_origins: Default::default(),
            rust_consumed_sources: consumed_sources,
            preview_fact_cache: fact_cache_stats,
            owner_opt_outs: Vec::new(),
        })
    }

    /// The deterministic repo-mode core of
    /// [`LanguageAdapter::analyze_repo`] with the working-set limit
    /// injected (#2109, #3554 PR C).
    ///
    /// Calls the producer-owned input authority
    /// (`select_repo_input_with_limit`) and the native evidence producer
    /// (`build_repo_evidence`), then projects onto the shared
    /// `LanguageRepoResult`: findings keep their native Python diff-mode
    /// shape, counts come from the input authority, harness projections
    /// stay empty (no registrations in repo mode), and a capped/partial run
    /// discloses itself through `partial_reason` so the pipeline records a
    /// partial `LanguageRun` that gates fail closed on.
    pub(in crate::analysis::language::python) fn analyze_repo_with_limit(
        root: &Path,
        working_set_limit: repo::RepoWorkingSetLimit,
    ) -> Result<LanguageRepoResult, String> {
        let input = repo::select_repo_input_with_limit(root, working_set_limit);
        let evidence = repo::build_repo_evidence(&input, root);
        let partial_reason = repo::partial_disclosure(&evidence);
        let production_files = input.production_files.len();
        let skipped_files = evidence.counts.skipped;
        Ok(LanguageRepoResult {
            value_origins: evidence.value_origins,
            findings: evidence.findings,
            // No test-harness registry registrations exist in repo mode
            // (#3532): the projection is empty.
            harness_projections: Vec::new(),
            production_files,
            skipped_files,
            partial_reason,
            file_accounting: repo::file_accounting(&input),
            rust_diagnostic_origins: Default::default(),
            rust_consumed_sources: Default::default(),
        })
    }
}

// New tests: put them in the tested module's own `#[cfg(test)] mod tests;`
// (file `<module>/tests.rs`), not in a new entry here. Entries appended to
// this list from independent PRs collide in the merge queue (#19099).

#[cfg(test)]
mod parse_budget_limitation_tests;

#[cfg(test)]
mod property_assertion_tests;

mod raising_calls;
#[cfg(test)]
mod raising_calls_tests;

#[cfg(test)]
mod apart_definitions_tests;

#[cfg(test)]
mod unreachable_assertion_tests;

#[cfg(test)]
mod wildcard_expected_tests;

#[cfg(test)]
mod and_short_circuit_tests;
#[cfg(test)]
mod arm_activation_tests;
#[cfg(test)]
mod enclosing_exit_tests;
#[cfg(test)]
mod handler_entry_tests;
#[cfg(test)]
mod integer_expression_tests;
#[cfg(test)]
mod loop_entry_tests;
#[cfg(test)]
mod negated_guard_tests;
#[cfg(test)]
mod str_affix_guard_tests;
#[cfg(test)]
mod unpassed_keyword_tests;

#[cfg(test)]
mod local_helper_reach_tests;

#[cfg(test)]
mod membership_activation_tests;
#[cfg(test)]
mod membership_constant_tests;

#[cfg(test)]
mod module_namesake_tests;
#[cfg(test)]
mod nested_result_tests;

#[cfg(test)]
mod returned_dict_local_tests;

#[cfg(test)]
mod guard_atoms_tests;
#[cfg(test)]
mod guard_or_len_tests;

#[cfg(test)]
mod guarded_statement_tests;

#[cfg(test)]
mod conditional_expression_tests;

#[cfg(test)]
mod assertion_selection_tests;

#[cfg(test)]
mod bool_oracle_tests;
#[cfg(test)]
mod derived_expectation_tests;
#[cfg(test)]
mod distinct_text_tests;
#[cfg(test)]
mod known_equality_helpers_tests;

#[cfg(test)]
mod collection_config_tests;

#[cfg(test)]
mod collection_config_nested_project_tests;

#[cfg(test)]
mod conftest_admission_tests;
#[cfg(test)]
mod everyday_shapes_tests;

#[cfg(test)]
mod source_facts_tests;

#[cfg(test)]
mod built_object_member_tests;
#[cfg(test)]
mod call_variant_tests;
#[cfg(test)]
mod closure_argument_tests;
#[cfg(test)]
mod compound_atom_boundary_tests;
#[cfg(test)]
mod connective_swap_tests;
#[cfg(test)]
mod constant_arithmetic_tests;
#[cfg(test)]
mod default_equal_keyword_tests;
#[cfg(test)]
mod deleted_lines_tests;
#[cfg(test)]
mod equal_sides_tests;
#[cfg(test)]
mod forwarded_param_tests;
#[cfg(test)]
mod owner_reentry_tests;
#[cfg(test)]
mod positional_only_marker_tests;
#[cfg(test)]
mod uncredited_bool_boundary_tests;

#[cfg(test)]
mod fixtures_tests;

#[cfg(test)]
mod fixture_substitution_tests;

#[cfg(test)]
mod import_writer_tests;
#[cfg(test)]
mod inert_tool_fixture_tests;
#[cfg(test)]
mod literal_fixture_tests;

#[cfg(test)]
mod param_fixture_tests;
#[cfg(test)]
mod parametrized_singleton_identity_tests;

#[cfg(test)]
mod case_keywords_tests;

#[cfg(test)]
mod dunder_class_method_relation_tests;
#[cfg(test)]
mod dunder_entry_tests;
#[cfg(test)]
mod dunder_truthiness_tests;
#[cfg(test)]
mod generated_machine_tests;
#[cfg(test)]
mod method_store_reference_tests;

#[cfg(test)]
mod module_field_tests;

#[cfg(test)]
mod helper_assertions_tests;

#[cfg(test)]
mod string_transform_tests;
#[cfg(test)]
mod swallowing_wrapper_tests;

#[cfg(test)]
mod helper_module_attribute_tests;

#[cfg(test)]
mod capability_disposition_tests;

#[cfg(test)]
mod approx_band_tests;
#[cfg(test)]
mod approx_behind_name_tests;
#[cfg(test)]
mod callee_patch_tests;
#[cfg(test)]
mod helper_inline_shape_tests;
#[cfg(test)]
mod helper_inline_tests;
#[cfg(test)]
mod literal_patch_tests;

#[cfg(test)]
mod cli_runner_tests;
#[cfg(test)]
mod cli_subcommand_tests;
#[cfg(test)]
mod cross_module_caller_tests;
#[cfg(test)]
mod dunder_helper_reach_tests;
#[cfg(test)]
mod helper_owner_call_tests;
#[cfg(test)]
mod receiver_attribute_call_tests;
#[cfg(test)]
mod same_class_caller_reach_tests;

#[cfg(test)]
mod body_guard_tests;
#[cfg(test)]
mod computed_argument_tests;
#[cfg(test)]
mod constructor_store_tests;
#[cfg(test)]
mod imported_literal_tests;
#[cfg(test)]
mod owner_method_result_tests;
#[cfg(test)]
mod owner_result_field_tests;
#[cfg(test)]
mod property_read_21864_tests;
#[cfg(test)]
mod property_read_tests;
#[cfg(test)]
mod repo_module_identity_tests;
#[cfg(test)]
mod test_body_writer_tests;
#[cfg(test)]
mod test_local_literal_tests;
#[cfg(test)]
mod test_module_constant_tests;
#[cfg(test)]
mod trailing_comment_tests;
#[cfg(test)]
mod value_helper_tests;

#[cfg(test)]
mod boundary_multiline_string_tests;
#[cfg(test)]
mod boundary_operand_sign_tests;
#[cfg(test)]
mod call_chain_tests;
#[cfg(test)]
mod compiled_package_shadow_tests;
#[cfg(test)]
mod cross_module_forwarder_tests;
#[cfg(test)]
mod foreign_receiver_boundary_tests;
#[cfg(test)]
mod forwarder_tests;
#[cfg(test)]
mod imported_call_operator_tests;
#[cfg(test)]
mod may_reach_tests;
#[cfg(test)]
mod module_value_tests;
#[cfg(test)]
mod project_case_bases_tests;

#[cfg(test)]
pub(crate) use module_value_tests::{
    python_module_fstring_reader_finding, python_module_reader_assertion_parses,
    python_module_string_reader_finding, python_module_value_without_import_identity,
};

#[cfg(test)]
mod new_declaration_tests;

#[cfg(test)]
mod python_tests;

#[cfg(test)]
mod long_line_cost_tests;

#[cfg(test)]
mod class_identity_tests;
#[cfg(test)]
mod imported_mixins_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod package_alias_tests;
#[cfg(test)]
mod project_import_identity_tests;
#[cfg(test)]
mod reexport_tests;

#[cfg(test)]
mod replaced_block_tests;

#[cfg(test)]
mod route_helper_tests;
#[cfg(test)]
mod route_identity_tests;

#[cfg(test)]
mod row_miss_tests;

#[cfg(test)]
pub(crate) use row_miss_tests::{python_direct_and_advisory_finding, python_miss_matrix_findings};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod import_adds_binding_tests;
#[cfg(test)]
mod inline_factory_return_tests;
#[cfg(test)]
mod library_decorators_tests;
#[cfg(test)]
mod loop_walk_tests;
#[cfg(test)]
mod one_line_body_tests;
#[cfg(test)]
mod overload_stub_tests;
#[cfg(test)]
mod range_activation_tests;
#[cfg(test)]
mod receiver_field_tests;
#[cfg(test)]
mod replaced_checks_tests;
#[cfg(test)]
mod returned_function_tests;
#[cfg(test)]
mod table_readers_tests;
#[cfg(test)]
mod type_checking_block_tests;
#[cfg(test)]
mod unemitted_stage_unknown_tests;
#[cfg(test)]
mod verdict_corpus_tests;

#[cfg(test)]
mod doctest_gate_tests;
#[cfg(test)]
mod line_index_tests;
