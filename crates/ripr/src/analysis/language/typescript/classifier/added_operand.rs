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
use crate::analysis::language::typescript::returned_value_witness::{
    runs_straight_through, strict_primitive_equality,
};

/// Whether a related test compares the result of a call with a value that only
/// the new version returns. `old` and `new` are the one replaced line.
pub(super) fn ts_added_operand_is_seen(
    (old, new): (&str, &str),
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    returns_expected: TsExpectedRun<'_>,
) -> bool {
    let is_added = ts_input_class_change(old, new, owner)
        .is_some_and(|change| matches!(change.kind, TsInputClassKind::AddedFallback { .. }));
    is_added
        && candidates.iter().any(|candidate| {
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
                let arguments = substitute_constant_arguments(
                    arguments,
                    test,
                    owner,
                    alias_map,
                    workspace_root,
                );
                let answer =
                    returns_expected(&arguments, assertion.expected_value_or_variant.as_deref()?)?;
                Some(answer.resolved.is_none() && answer.raw == PrimitiveMatch::OnlyNew)
            };
            test.assertions
                .iter()
                .any(|assertion| only_new_passes(assertion) == Some(true))
        })
}
