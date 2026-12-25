//! Exact discriminator coverage on a single TypeScript observation (#5529).
//! The family comes from the probe. The fact supplies support only after
//! the owner, the observed expression and the matcher have been checked.

use super::spread_override_guard::literal_value;
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Coverage<'a> {
    ExactlyDiscriminates,
    ObservesSurfaceButNotExact(&'a MissingDiscriminatorFact),
    Unresolved,
    NotApplicable,
}

pub(super) fn coverage<'a>(
    context: &TsRowMissContext<'a>,
    candidate: &TypeScriptRelatedCandidate<'_>,
    assertion: &TypeScriptAssertion,
    observation: TypeScriptChangedSinkObservation,
) -> Coverage<'a> {
    use Coverage::*;
    use TypeScriptChangedSinkObservation as Sink;
    let family = &context.probe_shape.family;
    // Match arms have no TypeScript discriminator producer. Predicate
    // coverage comes from the row's boundary activation instead.
    if !context.probe_shape.specific
        || matches!(
            family,
            ProbeFamily::Predicate | ProbeFamily::MatchArm | ProbeFamily::StaticUnknown
        )
        || observation == Sink::AffirmativelyOtherSink
        || !ts_oracle_kind_matches_seam(&assertion.oracle_kind, family)
    {
        return NotApplicable;
    }
    let Some(fact) = context.discriminator else {
        return NotApplicable;
    };
    if candidate.owner_path() != TypeScriptOwnerPathDisposition::TrustedOwnerPath
        || !candidate.relation.uses_oracle()
        || candidate.test.assertion_admission != TypeScriptAssertionAdmission::Recognized
        || assertion.has_dynamic_matcher_arg
    {
        return Unresolved;
    }
    if matches!(family, ProbeFamily::SideEffect | ProbeFamily::CallDeletion) {
        // A call count does not by itself pin the arguments of a call.
        return if observation.confirms()
            && assertion.mock_payload.as_ref().is_some_and(|payload| {
                payload.kind == TypeScriptMockPayloadKind::CalledWith
                    && pins_call_argument(payload, context.line_text)
                    && context
                        .credits
                        .mock_facts
                        .credits_in_test(payload, candidate.test)
            }) {
            ExactlyDiscriminates
        } else {
            Unresolved
        };
    }
    let Some(observed) = assertion.observed_expression.as_deref().map(str::trim) else {
        return Unresolved;
    };
    // A direct call can take an earlier return or skip the only throw.
    // The row does not prove an input-dependent branch was taken.
    if !single_statement(context.owner, context.line_text) {
        return Unresolved;
    }
    let direct = |text: &str| {
        ts_owner_call_names(
            candidate,
            context.owner,
            context.alias_map,
            context.workspace_root,
        )
        .iter()
        .any(|&name| {
            // Import-alias and default-import relations also list the
            // declared owner name. It need not be bound to this import.
            let bound = match candidate.relation {
                TypeScriptRelationKind::DirectOwnerCall => name == context.owner.name,
                TypeScriptRelationKind::ImportAliasOwnerCall
                | TypeScriptRelationKind::ImportedOwnerCall => name != context.owner.name,
                _ => false,
            };
            bound && classifier::observed_is_one_owner_call_spelling(text, name, &[])
        })
    };
    match family {
        // The strong-value guard deliberately does not classify weak
        // matchers. A direct comparison still observes the return surface.
        ProbeFamily::ReturnValue if direct(observed) => {
            if assertion.oracle_kind == OracleKind::RelationalCheck
                && assertion.oracle_strength == OracleStrength::Weak
                && assertion.expected_value_or_variant.is_some()
            {
                return ObservesSurfaceButNotExact(fact);
            }
            let Some(value) = context.line_text.trim().strip_prefix("return ") else {
                return Unresolved;
            };
            literal_pin(assertion, observation, value.trim_end_matches(';').trim())
        }
        ProbeFamily::FieldConstruction => {
            let Some(field) = context.credits.changed_field else {
                return Unresolved;
            };
            let Some((base, key)) = observed.rsplit_once('.') else {
                return Unresolved;
            };
            if key != field.key || !direct(base) {
                return Unresolved;
            }
            literal_pin(assertion, observation, &field.value)
        }
        ProbeFamily::ErrorPath => {
            // Non-value families have no value-observation guard. Require
            // the actual thunk to call this owner, and one changed throw.
            let error = context.error_facts;
            let Some(call) = observed.strip_prefix("() =>").map(str::trim) else {
                return Unresolved;
            };
            // A nested call in the argument list could throw first.
            if !error.sole_throw_site
                || !direct(call)
                || !probe_shape::typescript_call_parts(call)
                    .is_some_and(|(_, args)| args.is_empty() || literal_value(&args).is_some())
            {
                return Unresolved;
            }
            if assertion.oracle_kind == OracleKind::BroadError && assertion.argument_count == 0 {
                return ObservesSurfaceButNotExact(fact);
            }
            let Some(payload) = assertion.error_payload.as_ref() else {
                return Unresolved;
            };
            if payload.kind != TypeScriptErrorPayloadKind::ThrowsClass {
                return Unresolved;
            }
            let pinned = payload.expected.trim();
            let (Some(old), Some(new)) = (
                error.old_builtin_class.as_deref(),
                error.new_builtin_class.as_deref(),
            ) else {
                return Unresolved;
            };
            if candidate
                .test
                .scope_bindings
                .iter()
                .any(|binding| binding.name == pinned)
                || context.owner.params.iter().any(|param| param == pinned)
                || context
                    .owner
                    .imports
                    .iter()
                    .any(|import| import.local == pinned)
            {
                return Unresolved;
            }
            if error.builtin_class_only && pinned != "Error" && (pinned == old || pinned == new) {
                ExactlyDiscriminates
            } else if error.message_only
                && old == new
                && pinned == new
                && pinned != "Error"
                && error.old_message.is_some()
                && error.new_message.is_some()
                && has_single_literal_message(context.line_text, pinned)
                && class_check_is_the_only_statement(candidate.test, observed, pinned)
                // A module declaration can hide a built-in constructor even
                // when imports and the owner's parameters are unambiguous.
                && !candidate.test.imports_in_file.iter().any(|import| import.local == pinned)
                && context.workspace_root
                    .and_then(|root| classifier::owner_module_source(context.owner, root))
                    .is_some_and(|source| classifier::word_occurrences(&source, pinned) == 1)
            {
                ObservesSurfaceButNotExact(fact)
            } else {
                Unresolved
            }
        }
        _ => Unresolved,
    }
}

/// The finding's discriminator quotes the first literal. It must describe
/// the whole message, including when the message itself contains ` == `.
fn has_single_literal_message(line: &str, class: &str) -> bool {
    let argument = line
        .trim()
        .trim_end_matches(';')
        .trim_end()
        .strip_prefix("throw new ")
        .and_then(|text| text.strip_prefix(class))
        .and_then(|text| text.trim_start().strip_prefix('('))
        .and_then(|text| text.strip_suffix(')'));
    matches!(
        argument.and_then(|text| literal_value(text.trim())),
        Some(spread_override_guard::LiteralValue::Text(_))
    )
}

/// The shared reason describes the whole test. A second assertion, a helper
/// or a conditional can check the message outside the selected assertion.
fn class_check_is_the_only_statement(test: &TypeScriptTest, observed: &str, pinned: &str) -> bool {
    if test.assertions.len() != 1
        || test.conditional_registration.is_some()
        || test.factory_call_line.is_some()
        || test
            .scope_bindings
            .iter()
            .any(|binding| binding.name == "expect" && !binding.file_level)
    {
        return false;
    }
    let Some(body) = classifier::test_callback_block(&test.body_text) else {
        return false;
    };
    // The first arrow might be inside the test title. Match the callback
    // against the end of the registration too.
    let Some(ending) = test
        .body_text
        .trim_end()
        .trim_end_matches(';')
        .trim_end()
        .strip_suffix(')')
    else {
        return false;
    };
    if !ending.trim_end().ends_with(&format!("{{{body}}}")) {
        return false;
    }
    let body = body.trim();
    body.strip_suffix(';').unwrap_or(body).trim_end()
        == format!("expect({observed}).toThrow({pinned})")
}

fn single_statement(owner: &TypeScriptOwner, changed: &str) -> bool {
    let Some((header, body)) = owner
        .source_text
        .as_deref()
        .and_then(|text| text.split_once('{'))
    else {
        return false;
    };
    let header = header.trim_start();
    let header = header.strip_prefix("export ").unwrap_or(header);
    header.starts_with("function ")
        && !header.contains(['*', '='])
        && body
            .trim_end()
            .strip_suffix('}')
            .is_some_and(|statement| statement.trim() == changed.trim())
}

fn pins_call_argument(payload: &TypeScriptMockPayload, line: &str) -> bool {
    let Some((callee, args)) = probe_shape::typescript_call_parts(line) else {
        return false;
    };
    callee == payload.target
        && literal_value(&payload.expected)
            .is_some_and(|expected| Some(expected) == literal_value(&args))
}

fn literal_pin(
    assertion: &TypeScriptAssertion,
    observation: TypeScriptChangedSinkObservation,
    value: &str,
) -> Coverage<'static> {
    if observation.confirms()
        && assertion.oracle_kind == OracleKind::ExactValue
        && let Some(expected) = assertion
            .expected_value_or_variant
            .as_deref()
            .and_then(literal_value)
        && Some(expected) == literal_value(value)
    {
        Coverage::ExactlyDiscriminates
    } else {
        Coverage::Unresolved
    }
}
