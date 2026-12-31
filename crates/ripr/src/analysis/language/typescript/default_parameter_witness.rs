//! #17065: value-aware discrimination for a changed default parameter when
//! every related call omits it and infection reads `default_applied`.
//!
//! When the owner's returned expression is side-effect-free over literal
//! call arguments and default initializers, the old and new default values
//! can be evaluated statically. A strict exact assertion credits `exposed`
//! only when the expected literal equals exactly one of the two results.
//! Anything outside that closed envelope fails closed.

use super::*;

fn strict_primitive_equality(assertion: &TypeScriptAssertion) -> bool {
    matches!(
        assertion.matcher.as_str(),
        "toBe" | "toEqual" | "toStrictEqual"
    ) || assertion.compares_reference_identity
}

/// The single owner-level `return <expression>;` when the body is evaluable
/// on the call arguments and introduces no nested function before it.
fn evaluable_return_expression(
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<String> {
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) {
        return None;
    }
    let lines = owner_source_lines(owner, workspace_root)?;
    let mut return_expression = None;
    for (index, line) in lines.iter().enumerate().skip(1) {
        let masked = ts_mask_literals_and_comments(line);
        let trimmed = masked.trim();
        if trimmed.is_empty() || trimmed == "}" {
            if return_expression.is_some() {
                break;
            }
            continue;
        }
        if trimmed.contains("return") {
            let line_number = owner.start_line.checked_add(index)?;
            let expression = returned_line_expression(line)?;
            evaluable_return_lines(line_number, owner, workspace_root)?;
            if !changed_return_runs_unconditionally(line_number, owner, workspace_root) {
                return None;
            }
            if return_expression.is_some() {
                return None;
            }
            return_expression = Some(expression.to_string());
            continue;
        }
        return None;
    }
    return_expression
}

/// A witnessing summary line when value-aware evaluation shows the asserted
/// literal tracks the changed default on an omitting call read under
/// `default_applied`.
pub(crate) fn ts_changed_default_value_witness(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    binding: &super::unused_default_guard::ChangedDefaultBinding,
) -> Option<String> {
    let return_expression = evaluable_return_expression(owner, workspace_root)?;
    let params = &owner.params;
    if params.len() != binding.old_defaults.len() || params.len() != binding.new_defaults.len() {
        return None;
    }
    first_exact_call(
        owner,
        candidates,
        alias_map,
        workspace_root,
        |test, assertion, arguments, expected| {
            if arguments.len() > binding.change.index
                || !arguments.iter().all(|argument| {
                    !argument.contains("...")
                        && super::unused_default_guard::argument_evaluation_completes(argument)
                        && is_scalar_literal(argument.trim())
                })
                || literal_eval::expected_literal_splits_default_versions(
                    &owner.file,
                    &return_expression,
                    params,
                    arguments,
                    &binding.old_defaults,
                    &binding.new_defaults,
                    expected,
                ) != Some(true)
            {
                return None;
            }
            Some(format!(
                "The related test `{}` ({}:{}) calls `{}` without `{}` and compares the whole result with `{}`; under literal evaluation the old default `{}` and the new default `{}` make `{}` evaluate to different values, so the exact assertion discriminates the changed default.",
                test.name,
                test.file.display(),
                assertion.line,
                owner.name,
                binding.change.name,
                expected,
                binding
                    .old_defaults
                    .get(binding.change.index)
                    .and_then(|value| value.as_deref())
                    .unwrap_or("?"),
                binding
                    .new_defaults
                    .get(binding.change.index)
                    .and_then(|value| value.as_deref())
                    .unwrap_or("?"),
                return_expression,
            ))
        },
    )
}

/// The first `Some` of `witness` over the exact comparisons of the owner's
/// whole result with a scalar literal. It gets the call's arguments as written
/// and the asserted literal, and must itself refuse an argument whose
/// evaluation can throw or run code.
pub(super) fn first_exact_call(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    witness: impl Fn(&TypeScriptTest, &TypeScriptAssertion, &[String], &str) -> Option<String>,
) -> Option<String> {
    let separates = |assertion: &TypeScriptAssertion| {
        matches!(assertion.oracle_kind, OracleKind::ExactValue)
            && assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
            && strict_primitive_equality(assertion)
            && assertion.mock_payload.is_none()
            && assertion.error_payload.is_none()
            && assertion
                .expected_value_or_variant
                .as_deref()
                .is_some_and(|expected| is_scalar_literal(expected.trim()))
    };
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let test = candidate.test;
        if local_identifier_declared_in_test_body(&test.body_text, &owner.name) {
            continue;
        }
        let code = ts_mask_literals_and_comments(&test.body_text);
        if code.contains(".resolves") || code.contains(".rejects") {
            continue;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        let bare_is_owner = test.imports_in_file.iter().any(|import| {
            !import.namespace
                && import.local == owner.name
                && import.imported.as_deref() == Some(owner.name.as_str())
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
        });
        let aliases = import_alias_owner_locals(test, owner, alias_map, workspace_root);
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        for assertion in test
            .assertions
            .iter()
            .filter(|assertion| separates(assertion))
        {
            let Some(expected) = assertion.expected_value_or_variant.as_deref() else {
                continue;
            };
            let Some(arguments) =
                ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)
            else {
                continue;
            };
            if !observes_imported_owner_result(
                test,
                assertion,
                owner,
                &receivers,
                bare_is_owner,
                &aliases,
            ) {
                continue;
            }
            if let Some(found) = witness(test, assertion, &arguments, expected.trim()) {
                return Some(found);
            }
        }
    }
    None
}
