//! #17065: value-aware discrimination for a changed default parameter that a
//! related call omits, so infection reads `default_applied`.
//!
//! When the owner's body is one returned expression, on one line or several
//! (#20530), and that expression is side-effect-free over literal
//! call arguments and default initializers, the old and new default values
//! can be evaluated statically. A strict exact assertion credits `exposed`
//! only when the expected literal equals exactly one of the two results.
//! Anything outside that closed envelope fails closed.

use super::*;

pub(super) fn strict_primitive_equality(assertion: &TypeScriptAssertion) -> bool {
    matches!(
        assertion.matcher.as_str(),
        "toBe" | "toEqual" | "toStrictEqual"
    ) || assertion.compares_reference_identity
}

/// Whether `this.count + by` gives another result for each of the two defaults
/// of `by`, whatever the member holds. The member's value is not read, so only
/// one operator between one member of `this` and the changed parameter counts:
/// adding, taking away, or multiplying to a result that is not zero.
fn member_and_default_split(
    expression: &str,
    binding: &super::unused_default_guard::ChangedDefaultBinding,
    expected: &str,
) -> bool {
    let default_of = |defaults: &[Option<String>]| {
        defaults
            .get(binding.change.index)
            .cloned()
            .flatten()
            .map(|value| value.trim().to_string())
    };
    let (Some(old), Some(new)) = (
        default_of(&binding.old_defaults),
        default_of(&binding.new_defaults),
    ) else {
        return false;
    };
    let expression = expression.trim().trim_end_matches(';').trim_end();
    let name = binding.change.name.as_str();
    let is_member = |text: &str| {
        text.strip_prefix("this.").is_some_and(|member| {
            member
                .strip_prefix('#')
                .unwrap_or(member)
                .chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$'))
                && !member.is_empty()
        })
    };
    let Some(operator) = ['+', '-', '*'].into_iter().find(|operator| {
        expression
            .split_once(*operator)
            .is_some_and(|(left, right)| {
                let (left, right) = (left.trim(), right.trim());
                (is_member(left) && right == name) || (left == name && is_member(right))
            })
    }) else {
        return false;
    };
    // Whole numbers of an everyday size: no rounding can hide the change.
    let whole = |text: &str| {
        text.parse::<i64>()
            .ok()
            .filter(|value| value.unsigned_abs() < 1_000_000_000)
    };
    let quoted = |text: &str| text.starts_with(['\'', '"']) && !text.contains('\\');
    let expected = expected.trim();
    match (whole(&old), whole(&new)) {
        (Some(old), Some(new)) => {
            old != new
                && whole(expected).map_or(operator == '+' && quoted(expected), |value| {
                    operator != '*' || value != 0
                })
        }
        (None, None) => {
            operator == '+'
                && quoted(&old)
                && quoted(&new)
                && quoted(expected)
                && old.trim_matches(['\'', '"']) != new.trim_matches(['\'', '"'])
        }
        _ => false,
    }
}

/// The receivers a test may call the changed method on: the class itself for a
/// static method, otherwise `new Class(...)` written inline and each local
/// declared as one. The caller has already established that every call of the
/// method in the test is made on the owner's class (`ts_default_applied`).
fn method_receivers(owner: &TypeScriptOwner, body: &str) -> Option<Vec<String>> {
    let class_name = owner.class_name.as_deref()?;
    let first_line = owner.source_text.as_deref()?.lines().next()?;
    let head = first_line.split('(').next()?;
    if head.split_whitespace().any(|modifier| modifier == "static") {
        return Some(vec![class_name.to_string()]);
    }
    let mut receivers = Vec::new();
    for (class_at, _) in body.match_indices(class_name) {
        // `new K(` or, through a namespace import, `new m.K(`.
        let path = body[..class_at]
            .trim_end_matches(|ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '$' | '.'));
        let Some(at) = path.strip_suffix("new ").map(str::len) else {
            continue;
        };
        let after = class_at + class_name.len();
        let prefix = &body[path.len()..class_at];
        if !(prefix.is_empty() || prefix.ends_with('.')) {
            continue;
        }
        let constructed = &body[at..after];
        let rest = &body[after..];
        let Some(arguments) = rest.strip_prefix('(') else {
            continue;
        };
        if let Some(close) = arguments.find(')')
            && !arguments[..close].contains('(')
        {
            receivers.push(format!("{constructed}({})", &arguments[..close]));
        }
        // `c = new Counter()` or `c: Counter = new Counter()`.
        let local = body[..at].trim_end().strip_suffix('=').map(|before| {
            let before = before.trim_end();
            before
                .strip_suffix(class_name)
                .and_then(|typed| typed.trim_end().strip_suffix(':'))
                .map_or(before, str::trim_end)
        });
        if let Some(name) = local.and_then(|before| {
            before
                .rsplit(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
                .next()
        }) && !name.is_empty()
        {
            receivers.push(name.to_string());
        }
    }
    Some(receivers)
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
    let return_expression = binding.returned_expression.as_deref()?;
    let params = &owner.params;
    let method_owner = ts_default_method_owner(owner);
    if !method_owner
        && !matches!(
            owner.owner_kind,
            OwnerKind::Function | OwnerKind::ArrowFunction
        )
    {
        return None;
    }
    if params.len() != binding.old_defaults.len() || params.len() != binding.new_defaults.len() {
        return None;
    }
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
        let receivers = if method_owner {
            method_receivers(owner, &test.body_text)?
        } else {
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root)
        };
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
            let Some(mut arguments) =
                ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)
            else {
                continue;
            };
            // An explicit `undefined` takes the default as a missing argument
            // does; `null` does not.
            if arguments.len() == binding.change.index + 1
                && arguments
                    .last()
                    .is_some_and(|last| last.trim() == "undefined")
            {
                arguments.pop();
            }
            if arguments.len() > binding.change.index
                || !arguments.iter().all(|argument| {
                    !argument.contains("...")
                        && super::unused_default_guard::argument_evaluation_completes(argument)
                })
                || !arguments
                    .iter()
                    .all(|argument| is_scalar_literal(argument.trim()))
                || (!method_owner
                    && !observes_imported_owner_result(
                        test,
                        assertion,
                        owner,
                        &receivers,
                        bare_is_owner,
                        &aliases,
                    ))
            {
                continue;
            }
            let splits = literal_eval::expected_literal_splits_default_versions(
                &owner.file,
                return_expression,
                params,
                &arguments,
                &binding.old_defaults,
                &binding.new_defaults,
                expected.trim(),
            )
            .unwrap_or_else(|| {
                method_owner && member_and_default_split(return_expression, binding, expected)
            });
            if !splits {
                continue;
            }
            return Some(format!(
                "The related test `{}` ({}:{}) calls `{}` without `{}` and compares the whole result with `{}`; under literal evaluation the old default `{}` and the new default `{}` make `{}` evaluate to different values, so the exact assertion discriminates the changed default.",
                test.name,
                test.file.display(),
                assertion.line,
                owner.name,
                binding.change.name,
                expected.trim(),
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
            ));
        }
    }
    None
}
