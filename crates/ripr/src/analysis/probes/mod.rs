mod attribute_edits;
mod binding_predicate;
mod binding_return;
mod classify;
mod declaration_only;
mod diff;
mod expectations;
mod family;
mod folded_binding;
mod function_header;
pub(super) mod function_tail;
mod identifier_rename;
mod ids;
mod lexical;
mod macro_definition;
mod moved_item;
mod old_condition;
mod opening_lines;
mod path_only_argument;
mod propagation_boundary;
mod reindented_lines;
mod repo;
mod rewrapped_statement;
mod self_type_respelling;
mod unchanged_code_line;
mod verification_erased;

use crate::analysis::diagnostic_origin::ParserByteSpan;
use crate::domain::Probe;
use std::collections::BTreeMap;

pub(crate) use attribute_edits::unjudged_attribute_edits;
#[cfg(test)]
pub(crate) use binding_predicate::PredicateOperandSide;
pub(crate) use binding_predicate::{
    BindingPredicateResolution, BindingValueResolution, ChangedBindingPredicateUse,
    resolve_changed_binding_uses,
};
pub(crate) use binding_return::{
    ChangedBindingReturnFlow, ReturnFlowKind, resolve_changed_binding_return,
    struct_literal_fields, tuple_literal_elements,
};
pub(crate) use classify::parser_expression_for_probe;
pub(crate) use diff::changed_lines_only_in_test_code;
pub(crate) use diff::file_is_composed_test_evidence;
pub(crate) use diff::probes_for_file_with_relations;
pub(crate) use diff::resolve_probe_base_line;
pub(crate) use diff::resolve_probe_source_currentness;
pub(crate) use diff::same_connectives;
pub(crate) use expectations::{expected_sinks, required_oracles};
pub(crate) use function_tail::realigned as realign_function_ends;
#[cfg(any(feature = "lang-python", feature = "lang-perl"))]
pub(crate) use ids::escape_id_path;
#[cfg(feature = "lang-typescript")]
pub(crate) use ids::normalize_expression;
#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
pub(crate) use ids::{collision_ordinals, collision_rank_key};
pub(crate) use ids::{
    escape_id_controls, fingerprint_probe_id, legacy_whole_line_diff_probe_id,
    normalize_rust_expression, sanitize_path,
};
pub(crate) use lexical::{
    compile_error_lines, inline_const_assertion_lines, is_compile_error_line,
    is_inline_const_assertion_line,
};
pub(crate) use macro_definition::{macro_definitions, verus_region_line_spans, verus_region_lines};
pub(crate) use old_condition::{before_is_whole_line_over_condition, old_condition_of_whole_line};
#[cfg(test)]
pub(crate) use repo::probes_for_repo_file;
pub(crate) use repo::probes_for_repo_file_seeded;
pub(crate) use verification_erased::changed_verification_only_lines;

/// The diff paired exactly one changed arm in a whole-function line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WholeFunctionArm {
    UniqueValue,
    RepeatedValue,
}

/// One seeded probe plus optional parser origin and #3294 binding relation.
#[derive(Clone, Debug)]
pub(crate) struct SeededProbe {
    pub probe: Probe,
    pub binding_relation: Option<ChangedBindingPredicateUse>,
    /// RIPR-SPEC-0357: the changed binding reaches the returned expression.
    pub binding_return: Option<ChangedBindingReturnFlow>,
    pub parser_span: Option<ParserByteSpan>,
    pub whole_function_arm: Option<WholeFunctionArm>,
    /// Original changed closing line; canonical identity alone cannot confirm activation.
    pub propagation_origin: Option<crate::analysis::diff::ChangedLine>,
    /// #11400: a returned expression that reads a changed `const`, standing
    /// in for the declaration line (`const_reader_returns`).
    pub const_reader: bool,
    /// #16302: an enclosing `unsafe fn` or unchecked-assumption boundary
    /// withdrew its own finding because this classified probe carries the
    /// edit on that line (#15348). The boundary's `unsafe_obligation` stop
    /// reason moves onto this probe's finding so the line still says it.
    pub enclosing_unsafe_obligation: bool,
}

impl SeededProbe {
    pub(crate) fn from_probe(probe: Probe) -> Self {
        Self {
            probe,
            binding_relation: None,
            binding_return: None,
            propagation_origin: None,
            parser_span: None,
            whole_function_arm: None,
            const_reader: false,
            enclosing_unsafe_obligation: false,
        }
    }

    pub(crate) fn with_span(probe: Probe, parser_span: ParserByteSpan) -> Self {
        Self {
            probe,
            binding_relation: None,
            binding_return: None,
            propagation_origin: None,
            parser_span: Some(parser_span),
            whole_function_arm: None,
            const_reader: false,
            enclosing_unsafe_obligation: false,
        }
    }

    pub(crate) fn maybe_with_span(probe: Probe, parser_span: Option<ParserByteSpan>) -> Self {
        match parser_span {
            Some(span) => Self::with_span(probe, span),
            None => Self::from_probe(probe),
        }
    }

    pub(crate) fn retargeted(probe: Probe, binding_relation: ChangedBindingPredicateUse) -> Self {
        Self {
            probe,
            binding_relation: Some(binding_relation),
            binding_return: None,
            propagation_origin: None,
            parser_span: None,
            whole_function_arm: None,
            const_reader: false,
            enclosing_unsafe_obligation: false,
        }
    }

    pub(crate) fn record_span(&self, parser_spans: &mut BTreeMap<String, ParserByteSpan>) {
        if let Some(span) = self.parser_span {
            parser_spans.insert(self.probe.id.0.clone(), span);
        }
    }
}

#[cfg(test)]
mod error_return_boundary_tests;
#[cfg(test)]
mod identifier_rename_tests;
#[cfg(test)]
mod parameter_boundary_tests;
#[cfg(test)]
mod record_field_boundary_tests;
#[cfg(test)]
mod replacement_identity_tests;
#[cfg(test)]
mod unsafe_interior_line_tests;
#[cfg(test)]
mod where_bound_boundary_tests;

#[cfg(test)]
mod propagation_boundary_tests;
