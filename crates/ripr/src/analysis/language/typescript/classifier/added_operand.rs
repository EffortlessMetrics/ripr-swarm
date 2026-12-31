//! An operand added to or dropped from a chain of `||` or `??` (#22621).
//!
//! `s === "a" || s === "c"` is decided by the value of `s`. The readings of
//! such an edit look for a falsy input, or for a returned literal the tests
//! expected before; neither names `"c"`. Running one tested call on both
//! versions does.

use super::{
    OracleStrength, Path, PrimitiveMatch, TsAliasMap, TsExpectedRun, TsInputClassKind,
    TypeScriptAssertion, TypeScriptOwner, TypeScriptRelatedCandidate,
    assertion_expected_side_is_pinned, is_ident_byte, local_identifier_declared_in_test_body,
    substitute_constant_arguments, ts_input_class_change, ts_mask_literals_and_comments,
    ts_observed_owner_call_arguments, ts_owner_call_names, ts_whole_owner_call_arguments,
    unshadowed_owner_namespace_receivers,
};
use crate::analysis::committed_source::read_source_bytes;
use crate::analysis::language::typescript::returned_value_witness::{
    runs_straight_through, strict_primitive_equality,
};
use crate::analysis::language::typescript::{
    decode_source_bytes, parse_on_worker, source_type_for,
};

use oxc_ast::ast::BindingIdentifier;
use oxc_ast_visit::Visit;
use oxc_parser::Parser;

/// The globals an argument is read with.
const GLOBALS: [&str; 4] = ["undefined", "NaN", "Infinity", "Boolean"];

/// Whether an argument or the expected value names a global that the test file
/// gives a meaning of its own (`import { none as undefined } from "./none"`).
/// A file that is not read counts as one that does.
fn names_a_replaced_global<'t>(
    file: &Path,
    mut texts: impl Iterator<Item = &'t str>,
    workspace_root: Option<&Path>,
) -> bool {
    #[derive(Default)]
    struct Replaced(bool);
    impl<'a> Visit<'a> for Replaced {
        fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
            self.0 |= GLOBALS.contains(&name.name.as_str());
        }
    }
    let names_one = texts.any(|text| {
        ts_mask_literals_and_comments(text)
            .split(|letter: char| !(letter.is_alphanumeric() || matches!(letter, '_' | '$')))
            .any(|word| GLOBALS.contains(&word))
    });
    names_one
        && workspace_root
            .and_then(|root| read_source_bytes(root, file).ok().flatten())
            .and_then(decode_source_bytes)
            .and_then(|source| {
                parse_on_worker(file, &source, |file, source, allocator| {
                    let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
                    let mut replaced = Replaced::default();
                    replaced.visit_program(&parsed.program);
                    parsed.panicked || replaced.0
                })
                .ok()
            })
            .unwrap_or(true)
}

/// Whether an operand was added and a related test shows the difference.
/// `old` and `new` are the one replaced line.
pub(super) fn ts_added_operand_is_seen(
    (old, new): (&str, &str),
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    returns_expected: TsExpectedRun<'_>,
) -> bool {
    ts_input_class_change(old, new, owner)
        .is_some_and(|change| matches!(change.kind, TsInputClassKind::AddedFallback { .. }))
        && ts_only_new_version_passes(
            owner,
            candidates,
            alias_map,
            workspace_root,
            returns_expected,
        )
}

/// Whether a related test compares the result of a call with a value that only
/// the new version returns.
pub(super) fn ts_only_new_version_passes(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    returns_expected: TsExpectedRun<'_>,
) -> bool {
    candidates.iter().any(|candidate| {
        let test = candidate.test;
        if !candidate.relation.uses_oracle()
                || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
                // An assertion that another statement can skip shows nothing.
                || !runs_straight_through(&ts_mask_literals_and_comments(&test.body_text))
        {
            return false;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        let only_new_passes = |assertion: &TypeScriptAssertion| -> Option<bool> {
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
                || !assertion_expected_side_is_pinned(assertion)
                || !strict_primitive_equality(assertion)
                || assertion.settles_subject
                || assertion.error_payload.is_some()
            {
                return None;
            }
            let observed = assertion.observed_expression.as_deref()?.trim();
            // The call itself, or the local that holds its result.
            if !observed.bytes().all(is_ident_byte) {
                ts_whole_owner_call_arguments(observed, &names, owner, &receivers)?;
            }
            let arguments =
                ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)?;
            let arguments =
                substitute_constant_arguments(arguments, test, owner, alias_map, workspace_root);
            let expected = assertion.expected_value_or_variant.as_deref()?;
            let texts = arguments.iter().map(String::as_str).chain([expected]);
            if names_a_replaced_global(&test.file, texts, workspace_root) {
                return None;
            }
            let answer = returns_expected(&arguments, expected)?;
            Some(answer.resolved.is_none() && answer.raw == PrimitiveMatch::OnlyNew)
        };
        test.assertions
            .iter()
            .any(|assertion| only_new_passes(assertion) == Some(true))
    })
}
