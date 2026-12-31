//! Change classifier for the TypeScript preview adapter.

mod unread_check;

pub(super) mod added_guard;
mod added_operand;
mod blanked_bodies;
#[cfg(test)]
mod boundary_numeric_kind_tests;
mod changed_constant;
#[cfg(test)]
mod field_read_tests;
mod owner_mentions;
mod render_run;
mod unseen_change;
pub(super) use unseen_change::{compares_content, ts_results_alike, ts_use_beside_may_notice};

use super::inline_new_receiver::{INLINE_NEW_RECEIVER, rewrite_inline_new_receivers};
use super::local_constant::{
    BodyConstant, test_body_integer_constant, test_body_string_constant, test_file_integer_constant,
};
use super::nested_callback::{NestedCallback, changed_line_callback};
use super::version_run::{PrimitiveMatch, ReturnsExpected};
use super::whole_owner_value::{CallResult, observed_without_comments, whole_owner_call};
use super::*;
pub(super) use changed_constant::is_strictness_pair;
use changed_constant::{
    TsChangedConstant, array_argument_pins_length, changed_strictness, typescript_changed_constant,
    typescript_changed_operator,
};
pub(super) use owner_mentions::CallerText;
pub(crate) use owner_mentions::{
    body_calls_names, entry_calls_only_plain_assertions, has_dropped_calls_to_names,
};

mod mocked_call_argument;

mod class_field;
mod never_reached;
mod nullish_param_guard;
mod projected_read;

// ── Observation guard (RIPR-SPEC-0098) ───────────────────────────────────────

/// Tokenize an expression string into identifier tokens longer than 3 chars.
///
/// Only ASCII alphanumeric / underscore segments are kept. Segments adjacent
/// to a dot (`.`) or path separator (`:`) are excluded — both the qualifier
/// and the qualified member — so that shared names (e.g. `"amount"` from both
/// `props.amount * 9` and an unrelated bare `amount * 2`) do not spuriously
/// confirm: a dot-qualified name may belong to a different receiver.
fn identifier_tokens(expr: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut start: Option<usize> = None;
    for (idx, ch) in expr.char_indices() {
        if crate::analysis::is_name_letter(ch) || ch == '_' {
            if start.is_none() {
                start = Some(idx);
            }
        } else if let Some(segment_start) = start.take() {
            push_identifier_token(expr, segment_start, idx, &mut tokens);
        }
    }
    if let Some(segment_start) = start {
        push_identifier_token(expr, segment_start, expr.len(), &mut tokens);
    }
    tokens
}

/// Push `expr[segment_start..segment_end]` as a confirmation token unless it
/// is dot/path-adjacent (see [`identifier_tokens`]) or too short.
fn push_identifier_token(
    expr: &str,
    segment_start: usize,
    segment_end: usize,
    tokens: &mut Vec<String>,
) {
    let preceded_by_qualifier = expr[..segment_start]
        .chars()
        .next_back()
        .is_some_and(|ch| ch == '.' || ch == ':');
    let followed_by_qualifier = expr[segment_end..]
        .chars()
        .next()
        .is_some_and(|ch| ch == '.' || ch == ':');
    if preceded_by_qualifier || followed_by_qualifier {
        return;
    }
    let token = &expr[segment_start..segment_end];
    if token.len() > 3 && !VALUE_KEYWORD_TOKENS.contains(&token) {
        tokens.push(token.to_string());
    }
}

/// Value keywords and global literals (#17137). They name no binding, so a
/// shared `false` between the changed field value and an unrelated call
/// argument (`const result = program.verbose(false)`) is coincidence, not
/// a flow from the changed sub-expression into the observed expression.
const VALUE_KEYWORD_TOKENS: &[&str] = &[
    "true",
    "false",
    "null",
    "undefined",
    "this",
    "super",
    "void",
    "typeof",
    "instanceof",
    "Infinity",
    "delete",
    "await",
    "yield",
];

/// Synthesized template words that `typescript_call_effect_discriminator`
/// interpolates into its English-sentence discriminator (`call … includes …`,
/// `call … occurs`, `mock interaction … is called`, `log contains …`). They
/// are generator vocabulary, not changed code, so they must never serve as
/// confirmation tokens for the RIPR-SPEC-0098 observation guard.
const CALL_EFFECT_TEMPLATE_WORDS: &[&str] = &[
    "includes",
    "occurs",
    "matching",
    "called",
    "interaction",
    "contains",
    "mock",
    "with",
    "call",
    "log",
];

/// Strip the synthesized prefix that `typescript_missing_discriminator_value`
/// adds so we recover the raw changed sub-expression.
fn strip_synthesized_prefix(discriminator_value: &str) -> &str {
    // Prefixes added by probe_shape.rs:
    //   "return value == "  (ReturnValue)
    //   "<lhs> == "         (Predicate/FieldConstruction)
    //   "call ... includes " (SideEffect)
    //   "log contains "     (SideEffect console.log)
    //   "call "             (SideEffect bare call name)
    //   "throws "           (ErrorPath)
    if let Some(rest) = discriminator_value.strip_prefix("return value == ") {
        // The producer groups a loose top-level operator in parentheses
        // (#18993); the raw changed expression is the text inside them.
        return super::probe_shape::ungrouped_return_expression(rest);
    }
    for prefix in &["log contains ", "call ", "throws "] {
        if let Some(rest) = discriminator_value.strip_prefix(prefix) {
            return rest;
        }
    }
    // "<lhs> == <rhs>" form from boundary/field discriminator
    if let Some(idx) = discriminator_value.find(" == ") {
        // Return the right-hand side (the changed value)
        return &discriminator_value[idx + 4..];
    }
    discriminator_value
}

/// The change-specific credit facts the observation guard reads: mocked
/// payloads (RIPR-SPEC-0247) and credited class or match-object pins
/// (RIPR-SPEC-0249, RIPR-SPEC-0250).
#[derive(Clone, Copy)]
pub(crate) struct CreditFacts<'a> {
    pub(crate) mock_facts: &'a MockCallFacts,
    pub(crate) pin_facts: &'a PinFacts,
    pub(crate) push_facts: &'a super::push_argument_guard::PushArgumentFacts,
    /// #20484: assertions shown to fail on one version of a changed `push`
    /// into the returned array.
    pub(crate) returned_array_pins: &'a PinFacts,
    pub(crate) old_line_text: Option<&'a str>,
    /// The one field of a single-line returned object literal whose value
    /// changed, when the old line is known (RIPR-SPEC-0243 rule 17).
    pub(crate) changed_field: Option<&'a TypeScriptChangedField>,
    /// Every field whose value changed on the line. Empty when the shape is
    /// not a simple literal. `len() > 1` is the #14857 unresolvable-change
    /// case: no single changed field exists, but a read of a field the edit
    /// never touched still cannot witness the change.
    pub(crate) changed_fields: &'a [TypeScriptChangedField],
    pub(crate) unchanged_shorthand: Option<&'a str>,
    /// #17980: the old and new literal of a changed `return <literal>;`, or
    /// (#21734) of the changed fields of a returned object literal.
    pub(crate) changed_return: Option<&'a TypeScriptChangedReturnLiteral>,
    /// #18007: a key-level edit of a one-line returned literal (a key added,
    /// removed or renamed, or a spread member changed) and the fields it
    /// provably leaves alone.
    pub(crate) key_change: Option<&'a TypeScriptObjectKeyChange>,
    /// #22719: the keys that lead from a constant object to the changed line.
    pub(crate) constant_key: Option<&'a super::constant_key_guard::ConstantKeyPath>,
}

/// Shared inputs for row-local and aggregate changed-sink observation (#5528).
#[derive(Clone, Copy)]
pub(crate) struct TsChangedSinkObservationInput<'a> {
    pub(crate) probe_shape: &'a TypeScriptProbeShape,
    pub(crate) line_text: &'a str,
    pub(crate) owner: &'a TypeScriptOwner,
    pub(crate) alias_map: Option<&'a TsAliasMap>,
    pub(crate) workspace_root: Option<&'a Path>,
    pub(crate) credits: CreditFacts<'a>,
}

/// Returns `true` when there is static evidence that a strong assertion in one
/// of the oracle-eligible related tests observes the specific changed
/// sub-expression — not just some other part of the same function body.
///
/// This is the RIPR-SPEC-0098 observation guard, scoped to **effect families**
/// (SideEffect and CallDeletion) where the false-exposed pattern is clearest:
/// a call side-effect (e.g. `console.log("audit", amount*9)`) was being promoted
/// to Exposed by value-based `toBe`/`toEqual` assertions in the same test body
/// that assert the owner's UNCHANGED return value.
///
/// ### What the guard checks
///
/// The confirmation decision keys on **`oracle_kind`** — which the live oracle
/// extractor always populates (`oracle.rs`) — rather than relying on
/// `observed_expression`, which is optional metadata. For SideEffect /
/// CallDeletion families a strong assertion CONFIRMS (returns `true`,
/// stays Exposed) only when it actually witnesses a call effect:
/// 1. It is an effect-shape oracle
///    (`MockExpectation` | `Snapshot` | `WholeObjectEquality`) — these capture
///    mock-call expectations, serialized snapshots, or persisted whole-object
///    state, all of which observe side effects directly; OR
/// 2. It carries an `observed_expression` that either shares an exact changed
///    identifier token (> 3 chars, dot/path-adjacent segments excluded, same
///    `identifier_tokens` rules on both sides) or names a side-channel (an
///    expression that does NOT name the owner — e.g. a closure-local
///    side-effect variable or a captured mock). A pair of fixed literals
///    cannot read a side channel (#11244).
///
/// Value-shaped strong oracles (`ExactValue` / `ExactErrorVariant`) that observe
/// the owner's RETURN VALUE do NOT witness a `console.log`/side-effect change, so
/// they do not confirm. When the only strong oracles are value-shaped (or no
/// observed-expression metadata is available to prove a side-channel), the guard
/// **fails closed** and returns `false`, downgrading to WeaklyExposed.
///
/// ### Value families (ReturnValue / FieldConstruction)
///
/// A strong assertion confirms (returns `true`, stays Exposed) only when it
/// actually observes the changed sink:
/// 1. Its `oracle_kind` matches the seam family (the same filter
///    `strongest_family_matching_oracle` applies); AND
/// 2. Its `observed_expression` either references the owner (the owner name or
///    an owner call, e.g. `expect(applyDiscount(100, 10))`) or contains a
///    changed token from the changed sub-expression.
///
/// A RIPR-SPEC-0250 match-object pin credited in `pin_facts` also confirms,
/// although its default reading is weak: its guard already proved it
/// observes the whole owner result.
///
/// One-hop local aliasing: a bare-local observed_expression
/// (`t.is(result, 3)`) also confirms when the test body initializes that
/// local from an expression referencing the owner or a changed token
/// (`const result = add(1, 2)`). Without this credit the guard would
/// falsely downgrade the canonical assert-the-return-value pattern and emit
/// repair packets for tests that already observe the changed sink — the
/// exact over-correction the RIPR-SPEC-0108 `must_stay_exposed` corpus
/// controls (`ts_ava_t_is_exact_value`, `ts_tape_equal_exact_value`) pin.
///
/// An assertion on an UNRELATED expression (`expect(formatDate(now))`, or a
/// local initialized from an unrelated call) does not witness
/// `return amount - 12;`: the changed value never escapes into the observed
/// expression, so the guard fails closed and the finding downgrades to
/// WeaklyExposed. This mirrors the sink-alignment evidence the Python
/// adapter already surfaces.
///
/// For all other families the guard always returns `true` (pre-guard
/// behaviour). SideEffect / CallDeletion behaviour is pinned and unchanged.
///
/// ### Fail-closed default (RIPR-SPEC-0098 hardening, #1235)
///
/// Earlier revisions returned `true` ("confirmed") when no strong assertion
/// carried `observed_expression` metadata. That was a fail-OPEN fallback:
/// "can't tell what's observed → assume observed → exposed", which is exactly the
/// over-claim this guard exists to kill. It is removed. The decision now keys on
/// `oracle_kind` (always populated live) plus an optional `observed_expression`
/// token / side-channel check; absence of `observed_expression` no longer
/// re-promotes a swallowed side effect to Exposed.
///
/// ### Whole identifiers and alias locals (RIPR-SPEC-0243 rules 6 and 7)
///
/// In the value branch "references the owner" and "contains a changed token"
/// are whole-identifier occurrences ([`ts_references_identifier`]): `address`
/// does not reference `add`, while the member segment in `ns.price(` does
/// reference `price`. The observed expression (and the one-hop initializer)
/// also references the owner when it names the `local` of an
/// `import { owner as local }` that gives the same test its
/// `ImportAliasOwnerCall` relation, or the `local` of a default import of
/// the owner's own default export behind an `ImportedOwnerCall` relation
/// (RIPR-SPEC-0251). The effect side-channel test below also checks admitted
/// free-function import locals, including mixed direct/aliased calls. It stays
/// a substring test (Decision 4): there a miss grants credit, so tightening it
/// would add credit.
pub(crate) fn ts_candidate_changed_sink_observation(
    input: TsChangedSinkObservationInput<'_>,
    candidate: &TypeScriptRelatedCandidate<'_>,
    focus_assertion: Option<&TypeScriptAssertion>,
) -> TypeScriptChangedSinkObservation {
    let TsChangedSinkObservationInput {
        probe_shape,
        line_text,
        owner,
        alias_map,
        workspace_root,
        credits,
    } = input;
    let CreditFacts {
        mock_facts,
        pin_facts,
        push_facts,
        returned_array_pins,
        old_line_text,
        changed_field,
        changed_fields,
        unchanged_shorthand,
        changed_return,
        key_change,
        constant_key,
    } = credits;
    let inline_changed_field = (changed_field.is_none() && old_line_text.is_some())
        .then(|| {
            super::parameter_stored_field_witness::inline_object_field_change(
                old_line_text,
                line_text,
            )
        })
        .flatten();
    let witness_field = changed_field.or(inline_changed_field.as_ref());
    let owner_name = owner.name.as_str();
    let change_facts = super::exact_actual_guard::change_facts(line_text, changed_fields);
    // Apply the guard to effect families (SideEffect / CallDeletion) and value
    // families (ReturnValue / FieldConstruction). All other families keep the
    // pre-guard (always-confirmed) behaviour.
    let value_family = matches!(
        probe_shape.family,
        ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction
    );
    if !value_family
        && !matches!(
            probe_shape.family,
            ProbeFamily::SideEffect | ProbeFamily::CallDeletion
        )
    {
        return TypeScriptChangedSinkObservation::NotApplicable;
    }

    // Collect changed identifier tokens from the discriminator value.
    let raw_discriminator = typescript_missing_discriminator_value(&probe_shape.family, line_text);
    let changed_tokens: Vec<String> = if let Some(field) = changed_field {
        // The changed field's own value, not the first field of the literal.
        identifier_tokens(&field.value)
            .into_iter()
            .filter(|tok| !CALL_EFFECT_TEMPLATE_WORDS.contains(&tok.as_str()))
            .collect()
    } else if let Some(ref disc) = raw_discriminator {
        let raw_expr = strip_synthesized_prefix(disc);
        identifier_tokens(raw_expr)
            .into_iter()
            .filter(|tok| !CALL_EFFECT_TEMPLATE_WORDS.contains(&tok.as_str()))
            .collect()
    } else {
        Vec::new()
    };

    // Fail-CLOSED: confirmation must be affirmatively established by at least one
    // strong assertion that actually witnesses the changed sink. We scan every
    // strong assertion in the oracle-eligible candidates and return `true` the
    // moment one of them qualifies. If none qualify, we downgrade — including
    // the case where no `observed_expression` metadata is available at all (the
    // former fail-OPEN `return true` fallback is deliberately gone: absence of
    // proof is not proof of observation).
    if !candidate.relation.uses_oracle() {
        return TypeScriptChangedSinkObservation::Unresolved;
    }
    let mut merged = TypeScriptChangedSinkObservation::Unresolved;
    for assertion in candidate
        .test
        .assertions
        .iter()
        .filter(|a| focus_assertion.is_none_or(|focus| std::ptr::eq(*a, focus)))
    {
        if push_facts.withhold(candidate.test, assertion) {
            continue;
        }
        // #20484 (RIPR-SPEC-0243 "Push into the returned array"): the push
        // reaches the returned array and this assertion tells the two apart.
        if !value_family && returned_array_pins.credits(&candidate.test.file, assertion) {
            return TypeScriptChangedSinkObservation::ConfirmedChangedSink;
        }
        // RIPR-SPEC-0247 rule 1: a credited literal mock-call payload is
        // the strong effect observer `strongest_family_matching_oracle`
        // read; the effect branch below confirms it by kind.
        let credited_mock = !value_family
            && matches!(assertion.oracle_kind, OracleKind::MockExpectation)
            && assertion
                .mock_payload
                .as_ref()
                .is_some_and(|payload| mock_facts.credits_in_test(payload, candidate.test));
        // RIPR-SPEC-0250: a credited `toMatchObject` pin lists the changed
        // field and observes the whole owner result, so it sees the sink.
        if value_family && pin_facts.credits(&candidate.test.file, assertion) {
            return TypeScriptChangedSinkObservation::ConfirmedChangedSink;
        }
        if assertion.oracle_strength.rank() < OracleStrength::Strong.rank() && !credited_mock {
            continue;
        }
        if value_family {
            // Value families (ReturnValue / FieldConstruction): the strong
            // assertion must MATCH the seam family (the same filter applied
            // to `strongest_strength`) and its observed_expression must
            // reference the owner (owner name or its call) or contain a
            // changed token from the changed sub-expression. An assertion
            // on an unrelated expression does not observe the changed
            // sink; absence of observed_expression fails closed too.
            if !ts_oracle_kind_matches_seam(&assertion.oracle_kind, &probe_shape.family) {
                continue;
            }
            let Some(ref observed) = assertion.observed_expression else {
                merged = merged.merge(TypeScriptChangedSinkObservation::Unresolved);
                continue;
            };
            // Rule 7: the owner's names for this test are the owner name
            // plus the alias-rename locals behind an
            // `ImportAliasOwnerCall` relation.
            let decorated_reach = candidate.relation == TypeScriptRelationKind::DecoratedMethodCall;
            let mut owner_names: Vec<&str> = if decorated_reach {
                // RIPR-SPEC-0243 rule 21: the test calls the decorated
                // method, whose result is the decorator's return value.
                owner
                    .module_entries
                    .iter()
                    .filter(|entry| entry.decorated.is_some())
                    .map(|entry| entry.name.as_str())
                    .collect()
            } else {
                vec![owner_name]
            };
            if candidate.relation == TypeScriptRelationKind::ImportAliasOwnerCall {
                owner_names.extend(import_alias_owner_locals(
                    candidate.test,
                    owner,
                    alias_map,
                    workspace_root,
                ));
            }
            // RIPR-SPEC-0251: a default import of the owner's own
            // default export calls the owner under its local name.
            if candidate.relation == TypeScriptRelationKind::ImportedOwnerCall {
                owner_names.extend(default_import_owner_locals(
                    candidate.test,
                    owner,
                    alias_map,
                    workspace_root,
                ));
            }
            // Rule 6: whole-identifier occurrences only. Owner names are
            // identifiers, so a string literal or comment that spells one
            // (`expect('p').toBe('p')`) is not a reference.
            // #7507: for bare-call owners (functions, not methods) a
            // member segment (`helper.cost(150)`) is not a reference to
            // the owner value — it reads another receiver's member, so it
            // cannot witness the changed sink. Only a BARE occurrence
            // (not preceded by `.`/`?.`/`!.`) confirms, plus a call
            // through a namespace receiver bound to the owner's own
            // module (`ns.price(150)` via `import * as ns`). Method
            // owners keep the legacy member-segment reading: their honest
            // needle IS `receiver.method(...)`.
            let observed_code = ts_mask_literals_and_comments(observed);
            // RIPR-SPEC-0243 rule 21: the credited assertion must call
            // the decorated method on a receiver of the decorated class;
            // an assertion on another class's same-named method sees
            // nothing of the decorator.
            if decorated_reach {
                if owner
                    .module_entries
                    .iter()
                    .filter_map(|entry| entry.decorated.as_ref().map(|d| (entry, d)))
                    .any(|(entry, _)| {
                        // The names this test constructs the class under:
                        // its own name, a named-import alias, or a default
                        // import's local name, minus any rebinding.
                        let constructors = constructor_names_for_method_owner(
                            candidate.test,
                            &module_entry_owner(owner, entry),
                            alias_map,
                            workspace_root,
                        );
                        ts_observes_decorated_method_call(
                            &observed_code,
                            &candidate.test.body_text,
                            &constructors,
                            &entry.name,
                        )
                    })
                {
                    return TypeScriptChangedSinkObservation::ConfirmedChangedSink;
                }
                continue;
            }
            // #7507/#7815: `typeof cost` observes the type string, not
            // the changed value. [`ts_masked_observes_owner`] excludes
            // only those consumed occurrences, so a mixed assertion
            // (`typeof price === 'function' ? price(150) : 0`) can
            // still witness the later value check.
            let owner_is_method = decorated_reach
                || matches!(owner.owner_kind, OwnerKind::Method | OwnerKind::ClassMethod);
            // Method owners keep the legacy member-segment reading: their
            // honest needle IS `receiver.method(...)`.
            let namespace_receivers = if owner_is_method {
                Vec::new()
            } else {
                unshadowed_owner_namespace_receivers(
                    candidate.test,
                    owner,
                    alias_map,
                    workspace_root,
                )
            };
            // #22719: `codes.B` for a change of `codes.A`. An expected value
            // that is no literal can read the changed key.
            if !assertion.has_dynamic_matcher_arg
                && constant_key.is_some_and(|path| path.only_other_keys(observed, &owner_names))
            {
                merged = merged.merge(TypeScriptChangedSinkObservation::AffirmativelyOtherSink);
                continue;
            }
            // #14857: only a direct read of the unchanged shorthand on a bare
            // owner call can establish this mismatch. A whole or compound
            // subject may also observe the edited explicit field.
            if let Some(sibling) = unchanged_shorthand
                && !owner_is_method
                && ts_direct_owner_call_reads_shorthand(observed, sibling, &owner_names)
            {
                merged = merged.merge(TypeScriptChangedSinkObservation::AffirmativelyOtherSink);
                continue;
            }
            // #14814: a read of a SIBLING field of the returned literal
            // observes a different field, so it cannot witness this change.
            // `expect(f().verbose)` while the edit moves `retries` must not
            // inherit the blanket owner-call confirmation below.
            if let Some(field) = changed_field
                && ts_value_observed_reads_sibling_field(
                    observed,
                    field,
                    &owner_names,
                    owner_is_method,
                    &namespace_receivers,
                    candidate.test,
                    &changed_tokens,
                )
            {
                merged = merged.merge(TypeScriptChangedSinkObservation::AffirmativelyOtherSink);
                continue;
            }
            // #14858: `f().retries.other` names the changed field but reads a
            // child of it the change does not move, so it cannot witness the
            // change either. A read of a moved child keeps the credit.
            if ts_value_observed_reads_unchanged_child(
                observed,
                changed_fields,
                &owner_names,
                owner_is_method,
                &namespace_receivers,
            ) {
                merged = merged.merge(TypeScriptChangedSinkObservation::AffirmativelyOtherSink);
                continue;
            }
            // #18007: a key-level edit (a key added, removed or renamed, or a
            // spread member changed) has no changed field, but a read of a
            // field it provably leaves alone cannot witness it either.
            if let Some(change) = key_change
                && ts_value_observed_reads_key_change_untouched_field(
                    observed,
                    change,
                    &owner_names,
                    owner_is_method,
                    &namespace_receivers,
                    candidate.test,
                    &changed_tokens,
                )
            {
                merged = merged.merge(TypeScriptChangedSinkObservation::AffirmativelyOtherSink);
                continue;
            }
            // #17980: `f().length`, `f()[0]`, `f().includes(x)` or `f() > n`
            // that is the same for the old and the new returned literal.
            if changed_return.is_some_and(|change| {
                change.rules_out(
                    candidate.test,
                    assertion,
                    &owner_names,
                    &namespace_receivers,
                )
            }) {
                merged = merged.merge(TypeScriptChangedSinkObservation::AffirmativelyOtherSink);
                continue;
            }
            // #14857: when the edit moves TWO OR MORE values of the returned
            // literal, `changed_field` is `None` and the guard above is
            // skipped. A read of a field the change never touched still cannot
            // witness it; a read of either changed field keeps the credit.
            if changed_fields.len() > 1
                && ts_value_observed_reads_untouched_field(
                    observed,
                    changed_fields,
                    &owner_names,
                    owner_is_method,
                    &namespace_receivers,
                    candidate.test,
                    &changed_tokens,
                )
            {
                merged = merged.merge(TypeScriptChangedSinkObservation::AffirmativelyOtherSink);
                continue;
            }
            // #18185: an exact assertion whose every owner reference sits in
            // a collapsing projection (`f(1) > 0`, `Math.sign(f(1))`,
            // `String(f(1)).length`) passes on both versions. A projection
            // #17980 computed as different for the old and the new returned
            // literal is a witness, so the guard steps aside for it.
            if assertion.oracle_kind == OracleKind::ExactValue
                && !changed_return.is_some_and(|change| {
                    change.separated_by(observed, &owner_names, &namespace_receivers)
                })
                && super::exact_actual_guard::exact_actual_is_lossy_around_owner(
                    observed,
                    &owner_names,
                    change_facts,
                )
            {
                merged = merged.merge(TypeScriptChangedSinkObservation::AffirmativelyOtherSink);
                continue;
            }
            if ts_masked_observes_owner(
                &observed_code,
                &owner_names,
                owner_is_method,
                &namespace_receivers,
            ) {
                return TypeScriptChangedSinkObservation::ConfirmedChangedSink;
            }
            if let Some(field) = changed_field
                && matches!(
                    candidate.relation,
                    TypeScriptRelationKind::DirectOwnerCall
                        | TypeScriptRelationKind::ImportAliasOwnerCall
                        | TypeScriptRelationKind::ImportedOwnerCall
                )
                && destructured_result::witnesses(
                    candidate.test,
                    assertion,
                    field,
                    owner,
                    &owner_names,
                    line_text,
                    |other| {
                        changed_return.is_some_and(|change| {
                            change.rules_out(
                                candidate.test,
                                other,
                                &owner_names,
                                &namespace_receivers,
                            )
                        })
                    },
                )
            {
                return TypeScriptChangedSinkObservation::ConfirmedChangedSink;
            }
            if let Some(field) = witness_field
                && matches!(
                    candidate.relation,
                    TypeScriptRelationKind::DirectOwnerCall
                        | TypeScriptRelationKind::ImportAliasOwnerCall
                        | TypeScriptRelationKind::ImportedOwnerCall
                )
                && let Some(sink) = super::parameter_stored_field_witness::read_sink(
                    owner,
                    line_text,
                    field,
                    workspace_root,
                )
                && super::parameter_stored_field_witness::witnesses(
                    candidate.test,
                    assertion,
                    &sink,
                    field,
                    owner,
                    &owner_names,
                    &namespace_receivers,
                )
            {
                return TypeScriptChangedSinkObservation::ConfirmedChangedSink;
            }
            // RIPR-SPEC-0243 rule 17: `<owner call or alias of one>.<key>`
            // reads the changed field of the returned literal.
            if let Some(field) = changed_field
                && let Some(base) = observed
                    .trim()
                    .strip_suffix(field.key.as_str())
                    .and_then(|rest| rest.trim_end().strip_suffix('.'))
                && (ts_masked_observes_owner(
                    &ts_mask_literals_and_comments(base),
                    &owner_names,
                    owner_is_method,
                    &namespace_receivers,
                ) || ts_observed_local_aliases_owner(
                    base,
                    &owner_names,
                    &changed_tokens,
                    candidate.test,
                    owner_is_method,
                    &namespace_receivers,
                ))
            {
                return TypeScriptChangedSinkObservation::ConfirmedChangedSink;
            }
            if changed_tokens
                .iter()
                .any(|tok| ts_references_identifier(observed, tok))
            {
                return TypeScriptChangedSinkObservation::ConfirmedChangedSink;
            }
            // One-hop local aliasing (RIPR-SPEC-0108 must_stay_exposed
            // controls): `const result = add(1, 2)` asserted via
            // `t.is(result, 3)` still observes the changed sink — the
            // local is initialized from the owner call. Without this
            // credit the guard falsely downgrades the canonical
            // assert-the-return-value pattern.
            if ts_observed_local_aliases_owner(
                observed,
                &owner_names,
                &changed_tokens,
                candidate.test,
                owner_is_method,
                &namespace_receivers,
            ) {
                return TypeScriptChangedSinkObservation::ConfirmedChangedSink;
            }
            merged = merged.merge(
                if ts_value_assertion_affirmatively_other_sink(
                    observed,
                    &owner_names,
                    &changed_tokens,
                    candidate.test,
                    owner_is_method,
                    &namespace_receivers,
                ) {
                    TypeScriptChangedSinkObservation::AffirmativelyOtherSink
                } else {
                    TypeScriptChangedSinkObservation::Unresolved
                },
            );
            continue;
        }
        // Two fixed literals cannot read a changed effect, even when a
        // property key or string happens to name the changed call (#11244).
        // A separate assertion in this test can still observe the effect.
        if oracle::compares_fixed_literals(assertion, &candidate.test.file) {
            merged = merged.merge(TypeScriptChangedSinkObservation::AffirmativelyOtherSink);
            continue;
        }
        // RIPR-SPEC-0258 rule 3: a snapshot serializes only the value it names,
        // so on an effect seam it confirms only when it names the owner
        // call's result (or a local bound once to it). A snapshot of an
        // unrelated value, or of an expression the allowlist does not
        // read, neither confirms here nor falls through to the
        // side-channel reading below.
        if assertion.oracle_kind == OracleKind::Snapshot {
            if ts_snapshot_subject_is_owner_result(
                candidate,
                assertion,
                owner,
                alias_map,
                workspace_root,
            ) {
                return TypeScriptChangedSinkObservation::ConfirmedChangedSink;
            }
            continue;
        }
        // (1) Effect-shape oracle kinds confirm unconditionally: these ARE
        // effect observers (mock call expectation, snapshot, whole-object
        // equality capturing persisted state). This decision keys ONLY on
        // `oracle_kind`, which the live extractor always populates.
        if matches!(
            assertion.oracle_kind,
            OracleKind::MockExpectation | OracleKind::Snapshot | OracleKind::WholeObjectEquality
        ) {
            return TypeScriptChangedSinkObservation::ConfirmedChangedSink;
        }
        // (2) Optional `observed_expression` checks — only when the live
        // extractor retained the `expect(<expr>)` argument text. These can
        // only ADD confirmations; their absence never re-promotes.
        if let Some(ref observed) = assertion.observed_expression {
            // Token match: tokenize the observed expression with the SAME
            // `identifier_tokens` rules and require EXACT token equality.
            // A raw substring `observed.contains(tok)` false-confirms on
            // synthesized template words (e.g. a `.includes(...)` call in
            // the test) and on tokens merely embedded in a larger
            // identifier.
            if !changed_tokens.is_empty() {
                let observed_tokens = identifier_tokens(observed);
                if changed_tokens
                    .iter()
                    .any(|tok| observed_tokens.contains(tok))
                {
                    return TypeScriptChangedSinkObservation::ConfirmedChangedSink;
                }
            }
            // Side-channel: the observed expression does NOT name the owner,
            // so it is asserting something other than the owner return value
            // (a closure-local side-effect variable, a captured mock result,
            // or any side-channel) — conservatively treat it as observing
            // the effect.
            if observed.contains(owner_name) {
                merged = merged.merge(TypeScriptChangedSinkObservation::AffirmativelyOtherSink);
                continue;
            }
            // #7514: a renamed free-function owner still returns the
            // owner's value. Resolve both named and default locals even
            // when another call wins relation ranking. Method relations
            // must not borrow a same-named free export's identity.
            let mut effect_owner_names: Vec<&str> = vec![owner_name];
            if matches!(
                candidate.relation,
                TypeScriptRelationKind::DirectOwnerCall
                    | TypeScriptRelationKind::ImportAliasOwnerCall
                    | TypeScriptRelationKind::ImportedOwnerCall
            ) {
                effect_owner_names.extend(import_alias_owner_locals(
                    candidate.test,
                    owner,
                    alias_map,
                    workspace_root,
                ));
                effect_owner_names.extend(default_import_owner_locals(
                    candidate.test,
                    owner,
                    alias_map,
                    workspace_root,
                ));
            }
            let observes_owner_alias = effect_owner_names[1..]
                .iter()
                .any(|name| observed.contains(name));
            // #17392: a bare local bound once to the owner's own call
            // (`const result = owner(..); expect(result)`) observes the
            // owner's return value exactly as `expect(owner(..))` does, which
            // the owner-name check above already reads as another sink. It is
            // not a side channel for the changed effect. #18404: neither is a
            // local bound to a method call's result or a chain continued past
            // it (`const r = c.apply(..)`, `match(x).with(..).exhaustive()`),
            // nor a test-local wrapper call returning one (`f(1)`).
            // #17882: the same holds for any value the test builds only from
            // the owner call (a copied local, an assignment after the
            // declaration, a type assertion, a wrapper literal, arithmetic).
            if !observes_owner_alias
                && (ts_effect_observes_owner_result(observed, &effect_owner_names, candidate.test)
                    || super::effect_owner_result::observed_reads_only_owner_result(
                        observed,
                        &effect_owner_names,
                        candidate.test,
                    ))
            {
                merged = merged.merge(TypeScriptChangedSinkObservation::AffirmativelyOtherSink);
                continue;
            }
            if !observes_owner_alias {
                // #11244 staged-(b): the side-channel theory above over-claims
                // when the expression affirmatively observes a DIFFERENT sink:
                // a call to a non-owner/non-alias callee the test never binds
                // (`expect(formatDate(now)).toBe(...)`), or a bare local whose
                // single-declaration initializer is such a call. Downgrade
                // those fail-closed via `AffirmativelyOtherSink`. Bare locals
                // (and any other shape) with no resolvable foreign linkage —
                // the `sideEffectLog` channel-candidate shape — keep
                // confirming; absence of linkage is never foreign evidence.
                if ts_effect_observed_is_affirmatively_foreign(
                    observed,
                    &effect_owner_names,
                    &changed_tokens,
                    candidate.test,
                ) {
                    merged = merged.merge(TypeScriptChangedSinkObservation::AffirmativelyOtherSink);
                    continue;
                }
                // #18059: an exact assertion on state the changed statement
                // cannot write does not witness it.
                if !ts_effect_observed_may_reach_changed_statement(
                    observed,
                    line_text,
                    owner,
                    candidate.test,
                    alias_map,
                    workspace_root,
                ) {
                    merged = merged.merge(TypeScriptChangedSinkObservation::AffirmativelyOtherSink);
                    continue;
                }
                return TypeScriptChangedSinkObservation::ConfirmedChangedSink;
            }
        }
        if !value_family && assertion.oracle_strength.rank() >= OracleStrength::Strong.rank() {
            merged = merged.merge(if assertion.observed_expression.is_none() {
                TypeScriptChangedSinkObservation::Unresolved
            } else {
                TypeScriptChangedSinkObservation::AffirmativelyOtherSink
            });
        }
    }

    merged
}

pub(crate) fn ts_changed_value_is_observed(
    probe_shape: &TypeScriptProbeShape,
    line_text: &str,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    credits: CreditFacts<'_>,
) -> bool {
    let value_family = matches!(
        probe_shape.family,
        ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction
    );
    if !value_family
        && !matches!(
            probe_shape.family,
            ProbeFamily::SideEffect | ProbeFamily::CallDeletion
        )
    {
        return true;
    }
    let input = TsChangedSinkObservationInput {
        probe_shape,
        line_text,
        owner,
        alias_map,
        workspace_root,
        credits,
    };
    candidates.iter().any(|candidate| {
        candidate.relation.uses_oracle()
            && ts_candidate_changed_sink_observation(input, candidate, None).confirms()
    })
}

/// Row-local changed-sink observation over the family-relevant assertion (#5528).
pub(crate) fn ts_row_changed_sink_observation(
    input: TsChangedSinkObservationInput<'_>,
    candidate: &TypeScriptRelatedCandidate<'_>,
    focus_assertion: &TypeScriptAssertion,
) -> TypeScriptChangedSinkObservation {
    ts_candidate_changed_sink_observation(input, candidate, Some(focus_assertion))
}

/// Whether a value-family assertion that failed to confirm still has positive
/// evidence it observes a different sink (#5528). Derived members or calls on
/// a local initialized from the owner stay unresolved.
fn ts_value_assertion_affirmatively_other_sink(
    observed: &str,
    owner_names: &[&str],
    changed_tokens: &[String],
    test: &TypeScriptTest,
    owner_is_method: bool,
    namespace_receivers: &[String],
) -> bool {
    fn is_ident_byte(b: u8) -> bool {
        (b.is_ascii_alphanumeric() || !b.is_ascii()) || b == b'_' || b == b'$'
    }
    let observed = observed.trim();
    let root = observed
        .as_bytes()
        .iter()
        .position(|b| !is_ident_byte(*b))
        .map(|idx| &observed[..idx])
        .filter(|root| {
            !root.is_empty()
                && root
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
        })
        .unwrap_or(observed);
    if ts_observed_local_aliases_owner_with_mutation(
        root,
        owner_names,
        changed_tokens,
        test,
        owner_is_method,
        namespace_receivers,
        false,
    ) {
        return false;
    }
    let observed_code = ts_mask_literals_and_comments(observed);
    !owner_names
        .iter()
        .any(|name| ts_references_identifier(&observed_code, name))
}

/// Affirmative foreignness for the effect-branch side-channel check (#11244,
/// staged-(b) first slice).
///
/// The effect branch confirms when a strong assertion's observed expression
/// names neither the owner, a changed token, nor an admitted alias — on the
/// theory that it observes the effect through a side channel (a closure-local
/// variable, a captured mock result). That theory over-claims when the
/// expression affirmatively observes a DIFFERENT sink: a call to a
/// non-owner/non-alias callee the test never binds (`formatDate(now)`), or a
/// bare local whose single-declaration initializer is such a call
/// (`const other = formatDate(now); expect(other)...`).
///
/// Negative-evidence gating: only POSITIVE foreign evidence downgrades. A bare
/// local with no resolvable declaration (the `sideEffectLog` channel-candidate
/// shape), a call to a test-bound callee, an ambiguous (multi-declaration or
/// mutated) local, and any non-call member access keep confirming. In
/// particular, mere absence of linkage is never foreign evidence
/// (`scope_bindings` is empty in unit tests, so absence must not downgrade).
fn ts_effect_observed_is_affirmatively_foreign(
    observed: &str,
    owner_names: &[&str],
    changed_tokens: &[String],
    test: &TypeScriptTest,
) -> bool {
    // A bare local observes through its single-declaration initializer: only
    // a foreign-call initializer is affirmative evidence. An owner-call
    // initializer never reaches here (`ts_effect_observes_owner_result`
    // reads it as the owner's return, #17392); an unresolvable one keeps the
    // channel-candidate confirmation.
    if ts_effect_is_bare_identifier(observed)
        && let Some(initializer) = ts_effect_single_declaration_initializer(test, observed.trim())
        && ts_effect_call_callee_is_foreign(&initializer, owner_names, changed_tokens, test)
    {
        return true;
    }
    ts_effect_call_callee_is_foreign(observed, owner_names, changed_tokens, test)
}

pub(super) fn ts_direct_owner_call_reads_shorthand(
    observed: &str,
    sibling: &str,
    owner_names: &[&str],
) -> bool {
    let Some((base, read)) = observed.trim().rsplit_once('.') else {
        return false;
    };
    read.trim() == sibling
        && base
            .trim_end()
            .strip_suffix("()")
            .is_some_and(|callee| owner_names.contains(&callee.trim()))
}

/// #14814: whether `observed` reads a SIBLING field of the owner's returned
/// literal: the outermost plain field read of an expression whose base is the
/// owner call (or an admitted owner alias) names a field other than the
/// changed one.
///
/// `expect(f().verbose)` while the edit moves `retries` observes a different
/// field, so it cannot witness the changed one. Only a plain trailing field
/// read counts: a method call (`f().format()`), a nested read whose outermost
/// field IS the changed one (`f().config.retries`) and the whole result (`f()`)
/// keep the existing credit.
fn ts_value_observed_reads_sibling_field(
    observed: &str,
    changed: &TypeScriptChangedField,
    owner_names: &[&str],
    owner_is_method: bool,
    namespace_receivers: &[String],
    test: &TypeScriptTest,
    changed_tokens: &[String],
) -> bool {
    fn is_ident_char(ch: char) -> bool {
        crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'
    }
    let normalized = ts_normalize_bracket_field_reads(observed.trim());
    let masked = ts_mask_literals_and_comments(&normalized);
    let Some((base, read)) = masked.rsplit_once('.') else {
        return false;
    };
    let read = read.trim();
    if read.is_empty()
        || read == changed.key
        || !read
            .chars()
            .next()
            .is_some_and(|ch| ch.is_alphabetic() || ch == '_' || ch == '$')
        || !read.chars().all(is_ident_char)
    {
        return false;
    }
    let base = base.trim();
    if base.is_empty() {
        return false;
    }
    // The read path must not name the changed field anywhere: `f().retries.n`
    // reads THROUGH `retries`, so the outermost `n` is a projection of the
    // changed field, not a sibling. Only a path that never names it is a
    // sibling read (#14814 F3).
    //
    // The occurrence must be a MEMBER segment of an owner-rooted chain, not
    // any identifier that happens to spell the key. `f().retries || f().verbose`
    // reads the changed field off the owner and keeps the credit; a local
    // named `retries` in `retries && f().verbose` is not a field read and must
    // not, or the guard is skipped and the sibling is credited (#14814 round 3).
    if ts_masked_reads_changed_field_as_member(
        &masked,
        changed.key.as_str(),
        owner_names,
        owner_is_method,
        namespace_receivers,
    ) {
        return false;
    }
    // #14856: the same read through a one-hop local alias of the owner call
    // (`const cfg = f(); cfg.verbose`) is a sibling read too. A path that
    // reads THROUGH the changed field off the alias (`cfg.retries.n`) is a
    // projection of the change, not a sibling.
    if ts_masked_reads_key_as_alias_member(
        &masked,
        changed.key.as_str(),
        owner_names,
        owner_is_method,
        namespace_receivers,
        test,
        changed_tokens,
    ) {
        return false;
    }
    ts_sibling_base_is_owner_result(
        base,
        owner_names,
        owner_is_method,
        namespace_receivers,
        test,
        changed_tokens,
    )
}

/// Whether `base` (the expression a trailing field read hangs off) is the
/// owner's result: either the owner call itself, or a plain member chain
/// rooted at a one-hop local alias of that call (#14856, the same alias
/// credit [`ts_observed_local_aliases_owner`] grants a bare local). A
/// compound base, a foreign local and a mutated alias are not the owner's
/// result, so a read off them is not claimed as a sibling read.
fn ts_sibling_base_is_owner_result(
    base: &str,
    owner_names: &[&str],
    owner_is_method: bool,
    namespace_receivers: &[String],
    test: &TypeScriptTest,
    changed_tokens: &[String],
) -> bool {
    if ts_masked_observes_owner(base, owner_names, owner_is_method, namespace_receivers) {
        return true;
    }
    if !ts_chain_is_plain_projection(base) {
        return false;
    }
    let Some(root) = ts_chain_root_identifier(base) else {
        return false;
    };
    ts_observed_local_aliases_owner(
        root,
        owner_names,
        changed_tokens,
        test,
        owner_is_method,
        namespace_receivers,
    )
}

/// The root identifier of a plain member chain (`cfg?.nested` -> `cfg`),
/// or `None` when the chain does not start with an identifier.
fn ts_chain_root_identifier(base: &str) -> Option<&str> {
    let base = base.trim();
    let end = base.find(['.', '?', '!', '(', '[']).unwrap_or(base.len());
    let root = base[..end].trim();
    (!root.is_empty()).then_some(root)
}

/// Whether `masked` reads `key` as a member segment of a chain rooted at a
/// one-hop local alias of the owner call (`cfg.retries.n` for alias `cfg`).
/// The alias form of [`ts_masked_reads_changed_field_as_member`]: a bare
/// local spelling the key is not a field read.
fn ts_masked_reads_key_as_alias_member(
    masked: &str,
    key: &str,
    owner_names: &[&str],
    owner_is_method: bool,
    namespace_receivers: &[String],
    test: &TypeScriptTest,
    changed_tokens: &[String],
) -> bool {
    if key.is_empty() {
        return false;
    }
    // Split into identifier words rather than dot segments so a read of
    // the key inside a computed index (`cfg.items[cfg.selectedIndex]`)
    // or an unnormalized bracket form still counts as reading the key.
    // The input is literal-masked, so words cannot leak from strings.
    let mut words = masked
        .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'))
        .filter(|word| !word.is_empty());
    let Some(root) = words.next() else {
        return false;
    };
    if !ts_observed_local_aliases_owner(
        root,
        owner_names,
        changed_tokens,
        test,
        owner_is_method,
        namespace_receivers,
    ) {
        return false;
    }
    // A local bound to a projection of the owner result
    // (`const retries = buildConfig(5).retries`) holds the changed field
    // itself, so any read through that local reads through the change.
    if let Some(initializer) = ts_effect_single_declaration_initializer(test, root) {
        let normalized = ts_normalize_bracket_field_reads(initializer.trim());
        let init_masked = ts_mask_literals_and_comments(&normalized);
        if ts_masked_reads_changed_field_as_member(
            &init_masked,
            key,
            owner_names,
            owner_is_method,
            namespace_receivers,
        ) {
            return true;
        }
    }
    words.any(|word| word == key)
}

/// #14858: whether `observed` reads, directly off the owner call, a child of a
/// changed field that the change does not move: `f().retries.other` while the
/// edit turns `retries: 3` into `retries: { n: 5 }`.
///
/// The read must be `<owner call>.<changed key>.<child>`, the key read
/// directly off the owner call's result,
/// and the changed field's new value must be an object literal whose moved
/// children are known (see `TypeScriptChangedField::changed_children`). The
/// moved child (`f().retries.n`) and the whole field (`f().retries`) keep the
/// existing credit.
fn ts_value_observed_reads_unchanged_child(
    observed: &str,
    changed: &[TypeScriptChangedField],
    owner_names: &[&str],
    owner_is_method: bool,
    namespace_receivers: &[String],
) -> bool {
    fn is_ident(text: &str) -> bool {
        text.chars()
            .next()
            .is_some_and(|ch| ch.is_alphabetic() || ch == '_' || ch == '$')
            && text
                .chars()
                .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
    }
    let normalized = ts_normalize_bracket_field_reads(observed.trim());
    let masked = ts_mask_literals_and_comments(&normalized);
    let Some((path, child)) = masked.rsplit_once('.') else {
        return false;
    };
    let child = child.trim();
    let Some((base, key)) = path.rsplit_once('.') else {
        return false;
    };
    let key = key.trim();
    if !is_ident(child) || !is_ident(key) {
        return false;
    }
    let Some(field) = changed.iter().find(|field| field.key == key) else {
        return false;
    };
    let Some(moved) = field.changed_children() else {
        return false;
    };
    if moved.iter().any(|name| name == child) {
        return false;
    }
    let base = base.trim().trim_end_matches('?').trim_end();
    if base.is_empty() || !ts_chain_is_plain_projection(base) {
        return false;
    }
    // The changed key must sit directly on the owner call's result
    // (`f().retries.other`, `this.f()?.retries.other`): a deeper path
    // (`f().retries.retries.other`) or a wrapper (`wrap(f()).retries.other`)
    // reads some other value whose children this check does not know.
    if !ts_base_is_owner_call(base, owner_names) {
        return false;
    }
    ts_masked_observes_owner(base, owner_names, owner_is_method, namespace_receivers)
}

/// #14858: whether `base` ends in a call of an owner name, `f(...)` or
/// `recv.f(...)`, so a member read on it reads the owner's result directly.
fn ts_base_is_owner_call(base: &str, owner_names: &[&str]) -> bool {
    let Some(without_close) = base.strip_suffix(')') else {
        return false;
    };
    let mut depth = 0usize;
    let mut open_at = None;
    for (offset, character) in without_close.char_indices().rev() {
        match character {
            ')' => depth += 1,
            '(' if depth == 0 => {
                open_at = Some(offset);
                break;
            }
            '(' => depth -= 1,
            _ => {}
        }
    }
    let Some(callee) = open_at.and_then(|at| without_close.get(..at)) else {
        return false;
    };
    let callee = callee.trim_end().trim_end_matches("?.").trim_end();
    owner_names.iter().any(|name| {
        callee.strip_suffix(name).is_some_and(|before| {
            !before
                .chars()
                .next_back()
                .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
        })
    })
}

/// #14857: whether `observed` reads a field of the owner's returned literal
/// that the edit did NOT change, when the change could not be reduced to one
/// field (two or more values moved on the line).
///
/// `expect(f().timeout)` while the edit moves `retries` and `verbose` reads a
/// field the change never touched, so it cannot witness the change. A read
/// that names any changed field (`f().retries`, `f().retries.n`) keeps the
/// credit, as do the whole result (`f()`) and a method call (`f().format()`).
/// #18007: whether `observed` is a plain read, off the owner's result, of a
/// field a key-level edit provably leaves alone. A read of a key the literal
/// does not list may come from a spread member, so only a listed untouched
/// key counts.
fn ts_value_observed_reads_key_change_untouched_field(
    observed: &str,
    change: &TypeScriptObjectKeyChange,
    owner_names: &[&str],
    owner_is_method: bool,
    namespace_receivers: &[String],
    test: &TypeScriptTest,
    changed_tokens: &[String],
) -> bool {
    let normalized = ts_normalize_bracket_field_reads(observed.trim());
    let masked = ts_mask_literals_and_comments(&normalized);
    let Some((_, read)) = masked.rsplit_once('.') else {
        return false;
    };
    if !change.untouched.iter().any(|key| key == read.trim()) {
        return false;
    }
    // The touched keys play the changed fields; a spread-only edit names
    // none, so a placeholder that no identifier read can equal stands in.
    let mut touched: Vec<TypeScriptChangedField> = change
        .touched
        .iter()
        .map(|key| TypeScriptChangedField {
            key: key.clone(),
            value: String::new(),
            old_value: String::new(),
        })
        .collect();
    if touched.is_empty() {
        touched.push(TypeScriptChangedField {
            key: "...".to_string(),
            value: String::new(),
            old_value: String::new(),
        });
    }
    ts_value_observed_reads_untouched_field(
        observed,
        &touched,
        owner_names,
        owner_is_method,
        namespace_receivers,
        test,
        changed_tokens,
    )
}

fn ts_value_observed_reads_untouched_field(
    observed: &str,
    changed: &[TypeScriptChangedField],
    owner_names: &[&str],
    owner_is_method: bool,
    namespace_receivers: &[String],
    test: &TypeScriptTest,
    changed_tokens: &[String],
) -> bool {
    fn is_ident_char(ch: char) -> bool {
        crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'
    }
    if changed.is_empty() {
        return false;
    }
    let normalized = ts_normalize_bracket_field_reads(observed.trim());
    let masked = ts_mask_literals_and_comments(&normalized);
    let Some((base, read)) = masked.rsplit_once('.') else {
        return false;
    };
    let read = read.trim();
    if read.is_empty()
        || !read
            .chars()
            .next()
            .is_some_and(|ch| ch.is_alphabetic() || ch == '_' || ch == '$')
        || !read.chars().all(is_ident_char)
    {
        return false;
    }
    // A read of any changed field is a read of the change, not a sibling.
    if changed.iter().any(|field| field.key == read) {
        return false;
    }
    // A path that names a changed field anywhere reads THROUGH it, so the
    // outermost segment is a projection of the change, not a sibling.
    if changed.iter().any(|field| {
        ts_masked_reads_changed_field_as_member(
            &masked,
            field.key.as_str(),
            owner_names,
            owner_is_method,
            namespace_receivers,
        )
    }) {
        return false;
    }
    // #14856: a path through a changed field off an alias local reads
    // THROUGH the change too (`cfg.retries.n`), not an untouched field.
    if changed.iter().any(|field| {
        ts_masked_reads_key_as_alias_member(
            &masked,
            field.key.as_str(),
            owner_names,
            owner_is_method,
            namespace_receivers,
            test,
            changed_tokens,
        )
    }) {
        return false;
    }
    let base = base.trim();
    if base.is_empty() {
        return false;
    }
    // #14857 round 1 (Devin): a compound base is not a projection of the
    // owner's result. In `f() ?? defaults.config` the trailing `config`
    // belongs to the fallback while the assertion receives the whole object
    // `f()` returns, so the read does witness the change and must keep its
    // credit. Only a plain member-access chain can be a sibling read.
    if !ts_chain_is_plain_projection(base) {
        return false;
    }
    ts_sibling_base_is_owner_result(
        base,
        owner_names,
        owner_is_method,
        namespace_receivers,
        test,
        changed_tokens,
    )
}

/// #14857/#14928: whether `base` is a plain projection of a call or
/// member-access chain rather than a compound expression. This is a grammar,
/// not an operator blacklist, so every base that is genuinely the owner's
/// result reaches the untouched-field guard:
///
/// ```text
/// base    := prefix* primary postfix* "?"?
/// prefix  := "!" | "await" | "new"
/// primary := identifier | "(" balanced ")"
/// postfix := "." identifier | "?." (identifier | call | index)
///          | "!" | call | index | "<" type-arguments ">" call
/// ```
///
/// `f()`, `a.f()`, `this.g()`, `f()?` (the split point of `f()?.field`),
/// `f<string>()`, `f()!` and `!f()` qualify. A top-level operator, a bare
/// comparison (`a < b`) and a type-argument list that does not open a call
/// do not: `f() ?? defaults`, `f() || fallback`, `cond ? a : b`, `a, b`.
pub(super) fn ts_chain_is_plain_projection(base: &str) -> bool {
    // Review of #15607: the grammar alone would drop bases the earlier
    // operator check already guarded (`void f()`, `~f()`, `delete f()`,
    // `[f()][0]`, `this.#impl()`), turning their reads back into `exposed`.
    // The guard is fail-closed, so a base qualifies when EITHER reading
    // calls it plain; neither can grant credit.
    ts_chain_has_no_top_level_operator(base) || ts_chain_matches_plain_grammar(base)
}

/// #14857: whether `base` holds no top-level operator, the original reading
/// of a plain member-access chain (`f()`, `a.f()`, `this.g()`, `f()?.n`). A
/// top-level operator means the assertion subject is not the owner's field
/// projection: `f() ?? defaults`, `f() || fallback`, `cond ? a : b`, `a, b`.
fn ts_chain_has_no_top_level_operator(base: &str) -> bool {
    let chars: Vec<char> = base.chars().collect();
    let mut depth = 0i32;
    for (i, ch) in chars.iter().copied().enumerate() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ if depth == 0 => {
                let next = chars.get(i + 1).copied();
                // `?.` and a trailing `?` (the split point of `f()?.field`)
                // are member access, not a ternary.
                let optional_chain = ch == '?' && matches!(next, None | Some('.'));
                let compound = matches!(
                    ch,
                    ',' | '=' | '+' | '-' | '*' | '/' | '%' | '<' | '>' | '|' | '&' | '!' | ':'
                ) || (ch == '?' && !optional_chain);
                if compound {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

/// #14928: the plain-chain grammar that admits what the operator check
/// refuses (see [`ts_chain_is_plain_projection`]).
fn ts_chain_matches_plain_grammar(base: &str) -> bool {
    fn is_ident_start(ch: char) -> bool {
        ch.is_alphabetic() || ch == '_' || ch == '$'
    }
    fn is_ident_char(ch: char) -> bool {
        crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'
    }
    fn skip_ws(chars: &[char], mut at: usize) -> usize {
        while chars.get(at).is_some_and(|ch| ch.is_whitespace()) {
            at += 1;
        }
        at
    }
    fn identifier_end(chars: &[char], at: usize) -> Option<usize> {
        if !chars.get(at).copied().is_some_and(is_ident_start) {
            return None;
        }
        let mut end = at + 1;
        while chars.get(end).copied().is_some_and(is_ident_char) {
            end += 1;
        }
        Some(end)
    }
    // The index just past the bracket that closes the one at `at`.
    fn group_end(chars: &[char], at: usize) -> Option<usize> {
        let mut depth = 0i32;
        for (offset, ch) in chars.get(at..)?.iter().enumerate() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(at + offset + 1);
                    }
                    if depth < 0 {
                        return None;
                    }
                }
                _ => {}
            }
        }
        None
    }
    // The index just past the `>` that closes the type-argument list opened
    // at `at`. `=>` inside a function type does not close it, and a logical
    // operator means the `<` was a comparison, not a type-argument list.
    fn type_arguments_end(chars: &[char], at: usize) -> Option<usize> {
        let mut angle = 0i32;
        let mut depth = 0i32;
        let mut i = at;
        let mut previous: Option<char> = None;
        while let Some(&ch) = chars.get(i) {
            let next = chars.get(i + 1).copied();
            match ch {
                // A call inside the list (`limit < f() > (b)`) is a value
                // expression, not a type: the `<` was a comparison.
                '(' if previous.is_some_and(|p| is_ident_char(p) || p == ')' || p == ']') => {
                    return None;
                }
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    depth -= 1;
                    if depth < 0 {
                        return None;
                    }
                }
                '<' => angle += 1,
                '=' if next == Some('>') => i += 1,
                '>' => {
                    angle -= 1;
                    if angle == 0 {
                        return (depth == 0).then_some(i + 1);
                    }
                }
                '|' if next == Some('|') => return None,
                '&' if next == Some('&') => return None,
                '=' | '+' | '-' | '*' | '/' | '%' | '!' if depth == 0 => return None,
                _ => {}
            }
            if !ch.is_whitespace() {
                previous = Some(ch);
            }
            i += 1;
        }
        None
    }

    let chars: Vec<char> = base.trim().chars().collect();
    let mut at = 0;
    // prefix*
    loop {
        at = skip_ws(&chars, at);
        if chars.get(at) == Some(&'!') && chars.get(at + 1) != Some(&'=') {
            at += 1;
            continue;
        }
        if let Some(end) = identifier_end(&chars, at) {
            let word: String = chars[at..end].iter().collect();
            if matches!(word.as_str(), "await" | "new")
                && chars.get(end).is_some_and(|ch| ch.is_whitespace())
            {
                at = end;
                continue;
            }
        }
        break;
    }
    // primary
    at = match chars.get(at) {
        Some('(') => match group_end(&chars, at) {
            Some(end) => end,
            None => return false,
        },
        _ => match identifier_end(&chars, at) {
            Some(end) => end,
            None => return false,
        },
    };
    // postfix*
    loop {
        at = skip_ws(&chars, at);
        let Some(&ch) = chars.get(at) else {
            return true;
        };
        let next = chars.get(at + 1).copied();
        at = match ch {
            '.' => match identifier_end(&chars, skip_ws(&chars, at + 1)) {
                Some(end) => end,
                None => return false,
            },
            '?' if next == Some('.') => {
                let after = skip_ws(&chars, at + 2);
                match chars.get(after) {
                    Some('(' | '[') => after,
                    _ => match identifier_end(&chars, after) {
                        Some(end) => end,
                        None => return false,
                    },
                }
            }
            // The split point of `f()?.field`: a trailing `?` is member access.
            '?' if skip_ws(&chars, at + 1) == chars.len() => return true,
            '!' if next != Some('=') => at + 1,
            '(' | '[' => match group_end(&chars, at) {
                Some(end) => end,
                None => return false,
            },
            '<' => {
                let Some(end) = type_arguments_end(&chars, at) else {
                    return false;
                };
                // Type arguments only belong to the chain when they open a
                // call: `f<string>()` or `f<string>?.()`.
                let after = skip_ws(&chars, end);
                let opens_call = chars.get(after) == Some(&'(')
                    || (chars.get(after) == Some(&'?')
                        && chars.get(after + 1) == Some(&'.')
                        && chars.get(skip_ws(&chars, after + 2)) == Some(&'('));
                if !opens_call {
                    return false;
                }
                end
            }
            _ => return false,
        };
    }
}

/// #14814 round 3: whether `masked` reads `key` as a member segment of a chain
/// rooted at the owner. A bare identifier that merely spells the key — a local,
/// a parameter, a name inside a masked literal — is not a field read, so it
/// must not keep the credit the sibling guard is about to withdraw.
///
/// `f().retries || f().verbose` and `f().retries?.n` qualify (the segment hangs
/// off the owner call); `retries && f().verbose` with a local `retries` does
/// not, and `other.retries` does not either, because its chain is not the
/// owner's.
fn ts_masked_reads_changed_field_as_member(
    masked: &str,
    key: &str,
    owner_names: &[&str],
    owner_is_method: bool,
    namespace_receivers: &[String],
) -> bool {
    fn is_ident_char(ch: char) -> bool {
        crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'
    }
    if key.is_empty() {
        return false;
    }
    masked.match_indices(key).any(|(at, _)| {
        let before = masked.get(..at).unwrap_or("");
        let after = masked.get(at + key.len()..).unwrap_or("");
        let whole_identifier = before
            .chars()
            .next_back()
            .is_none_or(|ch| !is_ident_char(ch))
            && after.chars().next().is_none_or(|ch| !is_ident_char(ch));
        if !whole_identifier {
            return false;
        }
        // A member segment: `.key` or `?.key`, with optional whitespace.
        let Some(prefix) = before.trim_end().strip_suffix('.') else {
            return false;
        };
        let prefix = prefix.trim_end().strip_suffix('?').unwrap_or(prefix);
        ts_masked_observes_owner(prefix, owner_names, owner_is_method, namespace_receivers)
    })
}

/// Rewrite bracket string-literal field reads (`f()["verbose"]`) as dotted
/// ones (`f().verbose`) so the sibling-field guard sees a field read in either
/// syntax (#14814 F1). Only a bracket whose contents are a bare identifier is
/// rewritten; index expressions, computed keys and keys with spaces are left
/// alone.
pub(super) fn ts_normalize_bracket_field_reads(text: &str) -> String {
    fn is_ident_char(ch: char) -> bool {
        crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let (head, tail) = rest.split_at(open);
        out.push_str(head);
        let after_bracket = &tail[1..];
        let quote = match after_bracket.chars().next() {
            Some(quote @ ('"' | '\'')) => quote,
            _ => {
                out.push('[');
                rest = after_bracket;
                continue;
            }
        };
        let inner = &after_bracket[quote.len_utf8()..];
        let Some(close) = inner.find(quote) else {
            out.push('[');
            rest = after_bracket;
            continue;
        };
        let name = &inner[..close];
        let after_name = &inner[close + quote.len_utf8()..];
        let bare_identifier = !name.is_empty()
            && name
                .chars()
                .next()
                .is_some_and(|ch| ch.is_alphabetic() || ch == '_' || ch == '$')
            && name.chars().all(is_ident_char);
        if bare_identifier && after_name.starts_with(']') {
            out.push('.');
            out.push_str(name);
            rest = &after_name[1..];
        } else {
            out.push('[');
            rest = after_bracket;
        }
    }
    out.push_str(rest);
    out
}

/// `true` when `text` is a bare identifier reference (no member access, call,
/// or other expression shape), mirroring the bare-identifier gate in
/// [`ts_observed_local_aliases_owner_with_mutation`].
fn ts_effect_is_bare_identifier(text: &str) -> bool {
    fn is_ident_byte(b: u8) -> bool {
        (b.is_ascii_alphanumeric() || !b.is_ascii()) || b == b'_' || b == b'$'
    }
    let ident = text.trim();
    let ident_bytes = ident.as_bytes();
    !ident_bytes.is_empty()
        && ((ident_bytes[0].is_ascii_alphabetic() || !ident_bytes[0].is_ascii())
            || ident_bytes[0] == b'_'
            || ident_bytes[0] == b'$')
        && ident_bytes.iter().all(|&b| is_ident_byte(b))
}

/// The initializer of `ident`'s declaration when the test body declares it
/// EXACTLY once (via [`single_local_initializer`]), or `None` when the name
/// is undeclared, declared repeatedly, or rewritten/escaped
/// ([`ts_test_local_is_mutated`]). None of those is affirmative evidence the
/// local holds a foreign call's result.
fn ts_effect_single_declaration_initializer(test: &TypeScriptTest, ident: &str) -> Option<String> {
    let declaration = single_local_initializer(test, ident)?;
    if ts_test_local_is_mutated(test, ident) {
        return None;
    }
    Some(declaration.initializer)
}

/// `true` when `observed` reads the owner's return value, or a value derived
/// from it, rather than a side channel for a changed effect.
///
/// #17392: a bare local the test declares exactly once, never rewrites, and
/// initializes from a whole-expression call to the owner or an admitted owner
/// alias, optionally awaited (`const result = owner(..)` or `const result =
/// await owner(..)`).
///
/// #18404: the same holds for a method call's result on any receiver and for
/// a chain continued past it, bound to a local or reached through a
/// test-local wrapper function ([`ts_effect_code_derives_from_owner_result`]).
/// Every other shape (an undeclared or mutated local, a read of an object the
/// owner only wrote, an owner call nested in an argument or callback) keeps
/// the existing reading.
fn ts_effect_observes_owner_result(
    observed: &str,
    owner_names: &[&str],
    test: &TypeScriptTest,
) -> bool {
    if ts_effect_is_bare_identifier(observed) {
        let ident = observed.trim();
        if let Some(initializer) = ts_effect_single_declaration_initializer(test, ident) {
            let initializer = initializer.trim();
            let call = ts_effect_strip_await(initializer);
            if ts_effect_bare_call_callee(call).is_some_and(|callee| owner_names.contains(&callee))
            {
                return true;
            }
        }
        return ts_effect_local_derives_from_owner_result(ident, owner_names, test, 0);
    }
    let code = ts_mask_literals_and_comments(observed);
    ts_effect_code_derives_from_owner_result(&code, None, owner_names, test, 0)
}

/// How many local-to-local hops [`ts_effect_code_derives_from_owner_result`]
/// follows before it stops looking (a cycle or a long alias chain).
const TS_EFFECT_OWNER_RESULT_HOPS: usize = 4;

/// `text` without one leading `await` keyword.
fn ts_effect_strip_await(text: &str) -> &str {
    text.strip_prefix("await")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map_or(text, str::trim_start)
}

/// `true` when the local `ident`, declared once in the test body, is
/// initialized from the owner's return value or a value derived from it
/// (#18404). The whole declaration statement is read, not just its first line
/// ([`ts_effect_single_declaration_statement`]), so a chain continued on later
/// lines (`match(x)\n  .with(..)\n  .exhaustive()`) counts.
fn ts_effect_local_derives_from_owner_result(
    ident: &str,
    owner_names: &[&str],
    test: &TypeScriptTest,
    hops: usize,
) -> bool {
    ts_effect_single_declaration_statement(test, ident, hops).is_some_and(|statement| {
        ts_effect_code_derives_from_owner_result(&statement, Some(ident), owner_names, test, hops)
    })
}

/// `true` when masked expression `code` (after an optional `await`) reads the
/// owner's return value or a value derived from it at its top level (#18404):
///
/// - it calls a member named as the owner outside every bracket
///   (`c.apply(..)`, `new Cart().apply(..)`, `makeCart().apply(..)`,
///   `match(x).with(..).with(..).exhaustive()`), whatever the receiver and
///   whatever the chain continues with: no link is established as another
///   class's method, so the result is read as the owner's;
/// - or its leading identifier is the owner itself, called
///   (`owner(..).toFixed()`);
/// - or its leading identifier is a test-body local that qualifies in turn,
///   read or called through (`const m = c.with(..); m.exhaustive()`);
/// - or its leading identifier is a test-body local wrapper function, called,
///   whose arrow body returns such a value (`const f = (x) =>
///   match(x).with(..).exhaustive(); f(1)`, ts-pattern's house style).
///
/// A field or index read off that value (`r.log`, `r[0]`, `owner(..).log`)
/// keeps the side-channel reading: the owner may return the very object the
/// changed effect writes (#17882). So does a method call on a local that a
/// statement of the test already ran (`counter.bump()`).
///
/// A call nested inside an argument or a callback
/// (`capture(() => c.apply(..))`) is not at the top level and keeps the
/// side-channel reading, as does an arrow-function value. Withholding is the
/// fail-closed direction: a top-level owner call never lends the side channel
/// a confirmation.
fn ts_effect_code_derives_from_owner_result(
    code: &str,
    self_ident: Option<&str>,
    owner_names: &[&str],
    test: &TypeScriptTest,
    hops: usize,
) -> bool {
    let mut code = ts_effect_strip_await(code.trim());
    // A parenthesized result that is the whole expression or is read further
    // (`(await c.apply(..)).done()`) is read through its parentheses.
    while let Some(inner) = code.strip_prefix('(')
        && let Some(close) = ts_effect_matching_close(inner)
    {
        let rest = inner[close + 1..].trim_start();
        let continues = rest.is_empty()
            || [".", "?.", "!.", "[", "as ", "satisfies "]
                .iter()
                .any(|next| rest.starts_with(next));
        if !continues {
            break;
        }
        if ts_effect_reads_a_field(rest) {
            return false;
        }
        if owner_names
            .iter()
            .any(|name| ts_effect_after_top_level_member_call(rest, name).is_some())
        {
            return true;
        }
        code = ts_effect_strip_await(inner[..close].trim());
    }
    if code.is_empty() || ts_effect_top_level_arrow(code) {
        return false;
    }
    if let Some(tail) = owner_names
        .iter()
        .find_map(|name| ts_effect_after_top_level_member_call(code, name))
    {
        return !ts_effect_reads_a_field(tail);
    }
    let root_end = code
        .find(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
        .unwrap_or(code.len());
    let root = &code[..root_end];
    if !ts_effect_is_bare_identifier(root) {
        return false;
    }
    let rest = code[root_end..].trim_start();
    if ts_effect_reads_a_field(rest) {
        return false;
    }
    let called = rest.starts_with('(') || rest.starts_with("?.(");
    if owner_names.contains(&root) {
        // The owner called, then continued: `owner(..).toFixed()`.
        return called || rest.starts_with('<');
    }
    if root == "this" || self_ident == Some(root) || hops >= TS_EFFECT_OWNER_RESULT_HOPS {
        return false;
    }
    if called {
        return ts_effect_local_wrapper_returns_owner_result(root, owner_names, test, hops + 1);
    }
    // Only a method call continued from the root (or the bare root) carries
    // the root's value forward; `root + x` does not.
    let continues = rest.is_empty()
        || rest.starts_with('.')
        || rest.starts_with("?.")
        || rest.starts_with("!.");
    // `counter.bump(); expect(counter.last())`: the statement ran part of the
    // value, so a later call on it may read what that part changed.
    continues
        && (rest.is_empty() || !ts_effect_local_runs_in_a_statement(test, root))
        && ts_effect_local_derives_from_owner_result(root, owner_names, test, hops + 1)
}

/// Whether a statement of the test body calls a member of the local `ident`
/// and drops the result (`counter.bump()`, `await store.save(1)`).
fn ts_effect_local_runs_in_a_statement(test: &TypeScriptTest, ident: &str) -> bool {
    ts_mask_literals_and_comments(&test.body_text)
        .split(['\n', ';', '{', '}'])
        .any(|statement| {
            ts_effect_strip_await(statement.trim())
                .strip_prefix(ident)
                .is_some_and(|rest| {
                    (rest.starts_with('.') || rest.starts_with("?.") || rest.starts_with("!."))
                        && rest.contains('(')
                })
        })
}

/// `true` when the test-body local `ident` is an arrow function whose body is
/// one returned expression that reads the owner's result
/// ([`ts_effect_code_derives_from_owner_result`]): a concise body
/// (`(x) => match(x).with(..).run()`) or a block holding only that return
/// (`(x) => { return match(x).with(..).exhaustive(); }`). Any other block,
/// which could return something else on another path, is not read.
fn ts_effect_local_wrapper_returns_owner_result(
    ident: &str,
    owner_names: &[&str],
    test: &TypeScriptTest,
    hops: usize,
) -> bool {
    let Some(statement) = ts_effect_single_declaration_statement(test, ident, hops) else {
        return false;
    };
    let Some(body) = ts_effect_arrow_body(&statement) else {
        return false;
    };
    let expression = match body.strip_prefix('{') {
        Some(block) => {
            let Some(close) = ts_effect_matching_close(block) else {
                return false;
            };
            if !block[close + 1..].trim().is_empty() {
                return false;
            }
            let inner = block[..close].trim();
            let Some(returned) = inner
                .strip_prefix("return")
                .filter(|rest| rest.starts_with(|c: char| c.is_whitespace() || c == '('))
            else {
                return false;
            };
            let returned = returned.trim();
            let returned = returned.strip_suffix(';').unwrap_or(returned);
            if ts_effect_has_top_level_byte(returned, b';') {
                return false;
            }
            returned.to_string()
        }
        None => body.to_string(),
    };
    ts_effect_code_derives_from_owner_result(&expression, Some(ident), owner_names, test, hops)
}

/// The body after the parameter list of a masked arrow-function initializer
/// (`(a, b) => body`, `async (a) => body`, `a => body`, `(a): T => body`,
/// `<T>(xs: T[]) => body`), or
/// `None` when the initializer is not an arrow function. A concise body
/// wrapped in one pair of parentheses is unwrapped.
fn ts_effect_arrow_body(statement: &str) -> Option<&str> {
    let text = statement.trim();
    let text = text
        .strip_prefix("async")
        .filter(|rest| rest.starts_with(|c: char| c.is_whitespace() || c == '('))
        .map_or(text, str::trim_start);
    // Type parameters (`<T>(xs: T[]) => ..`, `<A, B extends () => void>(..)`).
    let text = match text.strip_prefix('<') {
        Some(generics) => generics[ts_effect_type_parameters_close(generics)? + 1..].trim_start(),
        None => text,
    };
    let after_params = if let Some(params) = text.strip_prefix('(') {
        &params[ts_effect_matching_close(params)? + 1..]
    } else {
        let end =
            text.find(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))?;
        if !ts_effect_is_bare_identifier(&text[..end]) {
            return None;
        }
        &text[end..]
    };
    let arrow = after_params.find("=>")?;
    // Only a return-type annotation may sit between the parameters and `=>`.
    let between = after_params[..arrow].trim();
    if !(between.is_empty() || between.starts_with(':')) {
        return None;
    }
    let body = after_params[arrow + 2..].trim();
    if let Some(inner) = body.strip_prefix('(')
        && let Some(close) = ts_effect_matching_close(inner)
        && inner[close + 1..].trim().is_empty()
    {
        return Some(inner[..close].trim());
    }
    Some(body)
}

/// Byte offset of the `>` closing a type-parameter list within masked
/// `inner` (the text after its `<`), skipping the `>` of a nested `=>`, or
/// `None` when it never closes.
fn ts_effect_type_parameters_close(inner: &str) -> Option<usize> {
    let bytes = inner.as_bytes();
    let mut depth = 0usize;
    for (offset, &byte) in bytes.iter().enumerate() {
        match byte {
            b'<' => depth += 1,
            b'>' if offset > 0 && bytes[offset - 1] == b'=' => {}
            b'>' => {
                if depth == 0 {
                    return Some(offset);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

/// Byte offset, within masked `inner` (the text after an opening bracket), of
/// the closer that brings the depth below zero, or `None` when unbalanced.
fn ts_effect_matching_close(inner: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in inner.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                if depth == 0 {
                    return Some(offset);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

/// `true` when masked `code` holds `needle` outside every bracket.
fn ts_effect_has_top_level_byte(code: &str, needle: u8) -> bool {
    let mut depth = 0usize;
    for byte in code.bytes() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ if byte == needle && depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// The masked text (literals and comments blanked) of `ident`'s whole
/// initializer, when the test declares it exactly once and never reassigns it
/// ([`single_local_initializer`]).
///
/// The observed local itself must also never be written through or handed
/// to a call ([`ts_test_local_is_mutated`], as #17392 requires). A chain
/// root (`hops > 0`) is only read through (`m.exhaustive()` calls a method
/// on it, which that scan counts as a possible write), so it needs just the
/// single declaration.
fn ts_effect_single_declaration_statement(
    test: &TypeScriptTest,
    ident: &str,
    hops: usize,
) -> Option<String> {
    let declaration = single_local_initializer(test, ident)?;
    if hops == 0 && ts_test_local_is_mutated(test, ident) {
        return None;
    }
    Some(ts_mask_literals_and_comments(&declaration.initializer))
}

/// `true` when masked `code` has an `=>` outside every bracket, so the
/// expression is (or ends in) a function value rather than a call result.
fn ts_effect_top_level_arrow(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    for (index, &byte) in bytes.iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'=' if depth == 0 && bytes.get(index + 1) == Some(&b'>') => return true,
            _ => {}
        }
    }
    false
}

/// The text after the first call of a member named `name` outside every
/// bracket of masked `code`, from the call's own `(` or `<` on: `.name(`,
/// `?.name(`, `.name?.(` or `.name<T>(` (whitespace and line breaks allowed
/// between the parts), with `name` a whole identifier.
fn ts_effect_after_top_level_member_call<'a>(code: &'a str, name: &str) -> Option<&'a str> {
    if name.is_empty() {
        return None;
    }
    let mut depth = 0usize;
    for (index, byte) in code.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'.' if depth == 0 => {
                let Some(tail) = code[index + 1..].trim_start().strip_prefix(name) else {
                    continue;
                };
                if tail.starts_with(super::related_tests::is_javascript_identifier_char) {
                    continue;
                }
                if let Some(call) = ts_effect_call_after_name(tail) {
                    return Some(call);
                }
            }
            _ => {}
        }
    }
    None
}

/// `tail` from its `(` or `<` when the member name before it is called:
/// `(..)`, `?.(..)` or `<T>(..)`.
fn ts_effect_call_after_name(tail: &str) -> Option<&str> {
    let tail = tail.trim_start();
    let tail = tail.strip_prefix("?.").map_or(tail, str::trim_start);
    (tail.starts_with('(') || tail.starts_with('<')).then_some(tail)
}

/// `true` when masked `code`, the text that follows a value, reads a field or
/// an index off it (or off anything else) outside every bracket: `.log`,
/// `?.log`, `[0]`. A called member (`.done()`, `.map<T>(..)`) is not a field
/// read, and type arguments are skipped.
fn ts_effect_reads_a_field(code: &str) -> bool {
    let mut at = 0;
    while let Some(byte) = code.as_bytes().get(at) {
        // Empty inside a multi-byte character, which no arm below reads.
        let rest = code.get(at + 1..).unwrap_or_default();
        match byte {
            b'(' | b'{' => match ts_effect_matching_close(rest) {
                Some(close) => at += close + 1,
                None => return true,
            },
            b'<' => at += ts_effect_type_parameters_close(rest).map_or(0, |close| close + 1),
            b'[' => return true,
            b'.' => {
                let name = rest.trim_start();
                let tail =
                    name.trim_start_matches(super::related_tests::is_javascript_identifier_char);
                let named = name.starts_with(|ch: char| {
                    super::related_tests::is_javascript_identifier_char(ch) && !ch.is_ascii_digit()
                });
                if named && ts_effect_call_after_name(tail).is_none() {
                    return true;
                }
            }
            _ => {}
        }
        at += 1;
        while !code.is_char_boundary(at) {
            at += 1;
        }
    }
    false
}

/// #18059: initializer spellings that make a spy or mock, whose recorded
/// calls are written by the call it wraps rather than by naming it.
const TS_TEST_DOUBLE_FACTORIES: &[&str] = &[
    "mock.method(",
    "mock.fn(",
    "mock.getter(",
    "mock.setter(",
    "spyOn(",
    "vi.fn(",
    "jest.fn(",
    "sinon.",
    ".spy(",
    ".stub(",
];

/// #18782: factory spellings that wrap one named method of a receiver in
/// place (`spyOn(receiver, 'method')`).
const TS_METHOD_SPY_FACTORIES: &[&str] = &["spyOn(", "mock.method(", "sinon.spy(", "sinon.stub("];

/// How many times `name` occurs as a whole identifier in the code of `text`.
fn ts_identifier_occurrences(text: &str, name: &str) -> usize {
    ts_mask_literals_and_comments(text)
        .split(|c: char| !(crate::analysis::is_name_letter(c) || matches!(c, '_' | '$')))
        .filter(|token| *token == name)
        .count()
}

/// #18782: the `(receiver, method)` a test local spies on, when the local is
/// declared once, never reassigned, and initialized by a method-spy factory
/// call with a plain receiver path and a literal method name and nothing
/// else (a third argument makes an accessor spy).
fn ts_spied_method_of_local(test: &TypeScriptTest, local: &str) -> Option<(String, String)> {
    if local.is_empty() {
        return None;
    }
    let declaration = single_local_initializer(test, local)?;
    if ts_test_local_is_mutated(test, local) {
        return None;
    }
    let raw = declaration.initializer.trim();
    let masked = ts_mask_keeping_byte_offsets(raw);
    if masked.len() != raw.len() {
        return None;
    }
    let open = masked.find('(')?;
    let head = masked.get(..=open)?;
    let factory = TS_METHOD_SPY_FACTORIES
        .iter()
        .find(|factory| head.ends_with(**factory))?;
    let prefix = head.strip_suffix(factory)?;
    let prefix_ok = prefix
        .chars()
        .all(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.'))
        && (prefix.is_empty() || prefix.ends_with('.'));
    if !prefix_ok {
        return None;
    }
    let mut depth = 0usize;
    let mut close = None;
    let mut commas = Vec::new();
    for (index, ch) in masked.char_indices().skip(open) {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    close = Some(index);
                    break;
                }
            }
            ',' if depth == 1 => commas.push(index),
            _ => {}
        }
    }
    let close = close?;
    let [comma] = commas.as_slice() else {
        return None;
    };
    let receiver = raw.get(open + 1..*comma)?.trim();
    let name = raw.get(comma + 1..close)?.trim();
    let is_ident = |c: char| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$');
    let receiver_ok = !receiver.is_empty()
        && receiver.split('.').all(|segment| {
            !segment.is_empty()
                && segment.chars().all(is_ident)
                && !segment.starts_with(|c: char| c.is_ascii_digit())
        });
    let method = name
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
        .or_else(|| {
            name.strip_prefix('"')
                .and_then(|rest| rest.strip_suffix('"'))
        })?;
    (receiver_ok && !method.is_empty() && method.chars().all(is_ident))
        .then(|| (receiver.to_string(), method.to_string()))
}

/// #18059: `true` when a masked initializer is a literal that names no
/// binding (`0`, `''`, `[]`, `{ n: 1 }`, `null`).
fn ts_effect_literal_names_nothing(init: &str) -> bool {
    !init.is_empty()
        && init
            .split(|c: char| !(crate::analysis::is_name_letter(c) || matches!(c, '_' | '$')))
            .filter(|token| {
                token.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '$'))
            })
            .all(|token| matches!(token, "true" | "false" | "null" | "undefined"))
}

/// #18059: `true` when the test body mentions `root` only in its declaration
/// and in the asserted expression, so nothing else can write or alias it.
fn ts_effect_local_untouched(body: &str, root: &str, observed: &str) -> bool {
    let count = |text: &str| {
        ts_mask_literals_and_comments(text)
            .split(|c: char| !(crate::analysis::is_name_letter(c) || matches!(c, '_' | '$')))
            .filter(|token| *token == root)
            .count()
    };
    count(body) <= 1 + count(observed)
}

/// #18059: whether the state `observed` reads may be written by the changed
/// statement. Only a plain state read whose binding and callees resolve to
/// something unrelated answers `false`.
fn ts_effect_observed_may_reach_changed_statement(
    observed: &str,
    line_text: &str,
    owner: &TypeScriptOwner,
    test: &TypeScriptTest,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let root: String = observed
        .trim()
        .chars()
        .take_while(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$'))
        .collect();
    // #18782: a spy on one literal method records only that method's calls.
    // The assertion must read that one record, and the test must name the
    // spied receiver nowhere else (a second spy could rewire a sibling).
    if effect_target::is_plain_state_read(observed)
        && let Some((receiver, method)) = ts_spied_method_of_local(test, &root)
        && ts_identifier_occurrences(&test.body_text, receiver.split('.').next().unwrap_or("")) == 1
    {
        let source = workspace_root
            .and_then(|root| super::read_source_text(&root.join(&owner.file)))
            .map(super::bounded_read::normalize_crlf);
        // The test file's hooks, helpers and module statements must not be
        // able to forward a sibling method to the spied one.
        let receiver_root = receiver.split('.').next().unwrap_or("");
        let test_file_is_quiet = workspace_root
            .and_then(|root| super::read_source_text(&root.join(&test.file)))
            .map(super::bounded_read::normalize_crlf)
            .is_some_and(|text| {
                effect_target::receiver_is_only_spied_in_test_file(&text, receiver_root, &root)
                    && super::spy_test_file_names::file_names_are_known(
                        &text,
                        std::path::Path::new(&test.file),
                    )
            })
            // The owner's file is held to the same name allow-list: it
            // could patch the output stream or read its own text.
            && source.as_deref().is_some_and(|text| {
                super::spy_test_file_names::owner_file_names_are_known(text, &owner.file)
            });
        if test_file_is_quiet
            && !effect_target::changed_statement_may_call_spied_method(
                &receiver,
                &method,
                line_text,
                source.as_deref(),
            )
        {
            return false;
        }
    }
    // `fn.mock.calls` (Jest/Vitest/node:test) reads a call record.
    let reads_call_record = ts_mask_literals_and_comments(observed)
        .split(|c: char| !(crate::analysis::is_name_letter(c) || matches!(c, '_' | '$')))
        .filter(|segment| !segment.is_empty())
        .nth(1)
        == Some("mock");
    let mut built_class = None;
    // A literal or a computed expression (`'old'`, `[...x]`) has no root
    // name to resolve.
    let binding = if reads_call_record || root.is_empty() {
        effect_target::ObservedRoot::Opaque
    } else if let Some(import) = test
        .imports_in_file
        .iter()
        .find(|import| import.local == root)
    {
        // Only an unrenamed named import (`import { log }`) is the owner's own
        // name for the state. An alias (`log as l`), a namespace (`* as m`) or
        // a default import names it differently, so the owner's statement
        // cannot be matched by that name: keep the reading.
        if !import.namespace && import.imported.as_deref() == Some(root.as_str()) {
            effect_target::ObservedRoot::Plain
        } else {
            effect_target::ObservedRoot::Opaque
        }
    } else {
        match single_local_initializer(test, &root) {
            Some(declaration) => {
                let init = ts_mask_literals_and_comments(&declaration.initializer);
                let init = init.trim();
                if TS_TEST_DOUBLE_FACTORIES
                    .iter()
                    .any(|factory| init.contains(factory))
                {
                    effect_target::ObservedRoot::Opaque
                } else if init.starts_with("new ") {
                    built_class =
                        ts_built_owner_class(init, owner, test, alias_map, workspace_root);
                    effect_target::ObservedRoot::Built
                } else if ts_effect_literal_names_nothing(init)
                    && ts_effect_local_untouched(&test.body_text, &root, observed)
                {
                    effect_target::ObservedRoot::Untouched
                } else {
                    // `const seen = log`, `const r = day(0)`, `out.push(..)`:
                    // the local may hold or receive the state the change writes.
                    effect_target::ObservedRoot::Opaque
                }
            }
            None => effect_target::ObservedRoot::Opaque,
        }
    };
    let source = workspace_root
        .and_then(|root| super::read_source_text(&root.join(&owner.file)))
        .map(super::bounded_read::normalize_crlf);
    effect_target::observed_may_reach_changed_statement(
        observed,
        binding,
        line_text,
        source.as_deref(),
        built_class.as_deref(),
    )
}

/// #21511: the class name of a `new Name(..)` initializer (masked), when the
/// test imports `Name` from the owner's module under that same name.
fn ts_built_owner_class(
    init: &str,
    owner: &TypeScriptOwner,
    test: &TypeScriptTest,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<String> {
    let built = init.strip_prefix("new ")?.trim_start();
    let name: String = built
        .chars()
        .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
        .collect();
    let after = built.get(name.len()..)?.trim_start();
    if name.is_empty() || !after.starts_with(['(', '<']) {
        return None;
    }
    // The whole initializer is the construction: `new Box().items` is a
    // member of the instance, not the instance.
    let arguments = after.get(after.find('(')?..)?;
    let mut depth = 0usize;
    let mut close = None;
    for (at, c) in arguments.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    if !arguments
        .get(close? + 1..)?
        .trim()
        .trim_end_matches(';')
        .trim()
        .is_empty()
    {
        return None;
    }
    test.imports_in_file
        .iter()
        .any(|import| {
            !import.namespace
                && import.local == name
                && import.imported.as_deref() == Some(name.as_str())
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
        })
        .then_some(name)
}

/// `true` when `expr` is shaped as a call to a BARE callee (`callee(...)`)
/// that is affirmatively foreign: the callee names neither the owner, an
/// admitted alias, nor a changed token (whole-identifier,
/// [`ts_references_identifier`]), and the test never binds it — no body-local
/// declaration ([`local_identifier_declared_in_test_body`]), no
/// enclosing-scope binding (`scope_bindings`), and no import of that name
/// (`imports_in_file`).
///
/// An import binds the callee in the test file, so it is never affirmative
/// foreign evidence: a renamed same-named import from another module is the
/// classic effect-channel shape (`support.emitReceipt as discount` reading
/// the captured log), and static reading cannot see through it
/// (`unrelated_or_shadowed_imports_remain_real_effect_observers`).
///
/// Narrow by construction: member calls (`logger.format(...)`), bare
/// identifiers, and calls whose callee the test binds keep confirming.
fn ts_effect_call_callee_is_foreign(
    expr: &str,
    owner_names: &[&str],
    changed_tokens: &[String],
    test: &TypeScriptTest,
) -> bool {
    let Some(callee) = ts_effect_bare_call_callee(expr) else {
        return false;
    };
    if owner_names
        .iter()
        .any(|name| ts_references_identifier(callee, name))
        || changed_tokens
            .iter()
            .any(|tok| ts_references_identifier(callee, tok))
    {
        return false;
    }
    if test
        .imports_in_file
        .iter()
        .any(|import| import.local == callee)
    {
        return false;
    }
    !local_identifier_declared_in_test_body(&test.body_text, callee)
        && !test
            .scope_bindings
            .iter()
            .any(|binding| binding.name == callee)
}

/// The callee of `expr` when it is a single bare-callee call spanning the
/// whole expression (`name(...)`, with optional whitespace before the paren
/// and after the call). Member calls (`recv.name(`), bare identifiers, and
/// any call with trailing expression text (`formatDate(now) &&
/// sideEffectLog`, which also reads the channel) resolve to `None` — those
/// keep the side-channel confirmation.
fn ts_effect_bare_call_callee(expr: &str) -> Option<&str> {
    let trimmed = expr.trim();
    let open = trimmed.find('(')?;
    // The call must span the whole expression: trailing operators or
    // operands mean the assertion reads past the call, so the expression
    // is not a foreign-call observation.
    if !ts_effect_call_spans_expression(open, trimmed) {
        return None;
    }
    let callee = trimmed[..open].trim_end();
    // A member segment (`recv.name`) is not a bare identifier, so member
    // calls (including `?.` / `!.` chains, whose punctuation survives the
    // trim) are excluded here, not by the caller.
    ts_effect_is_bare_identifier(callee).then_some(callee)
}

/// `true` when the `(` at byte offset `open` in `text` closes (depth returns
/// to zero) with only whitespace after the match. String literals, template
/// spans, and comments are skipped so a paren inside one cannot close (or
/// unbalance) the scan; an unterminated construct fails closed by returning
/// `false`, keeping the side-channel confirmation.
fn ts_effect_call_spans_expression(open: usize, text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' | b'"' | b'`' => {
                let quote = bytes[i];
                i += 1;
                let mut closed = false;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                    } else if bytes[i] == quote {
                        closed = true;
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                if !closed {
                    return false;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                let mut closed = false;
                while i + 1 < bytes.len() {
                    if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        closed = true;
                        i += 2;
                        break;
                    }
                    i += 1;
                }
                if !closed {
                    return false;
                }
            }
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth = depth.saturating_sub(1);
                i += 1;
                if depth == 0 {
                    return text[i..].trim().is_empty();
                }
            }
            _ => {
                i += 1;
            }
        }
    }
    false
}

/// One-hop local aliasing credit for the value-family observation guard.
///
/// Test code conventionally captures the owner call in a local and asserts
/// that local (`const result = add(1, 2); t.is(result, 3)`). The bare-local
/// `observed_expression` carries no owner reference, but the changed value
/// flows into it through the initializer, so treating it as unobserved
/// would be a false downgrade that also flips `repair_packet_ready` on for
/// tests that already assert the changed value (the over-correction pinned
/// by the RIPR-SPEC-0108 `must_stay_exposed` corpus controls).
///
/// Conservatism: only a bare identifier qualifies (member or call
/// expressions were already decided by the direct owner / changed-token
/// checks), the assignment match requires whole-word identifier boundaries
/// and a single `=` (not `==` / `=>`), the initializer is read only up to
/// the next `;` or newline, and only the FIRST matching assignment in the
/// test body is considered. Any failure to resolve keeps the guard's
/// fail-closed downgrade.
///
/// #7497: a local the test rewrites or escapes ([`ts_test_local_is_mutated`])
/// observes the test's own write, so the one-hop credit stays unavailable.
///
/// #7813: the initializer uses the same owner-reference rule as the #7507
/// value guard. For a bare-call owner, `const r = helper.price(150)` is not
/// an observation of `export function price` — only a bare occurrence or a
/// call through an unshadowed owner-module namespace receiver confirms.
/// Method owners keep the legacy member-segment reading.
fn ts_observed_local_aliases_owner(
    observed: &str,
    owner_names: &[&str],
    changed_tokens: &[String],
    test: &TypeScriptTest,
    owner_is_method: bool,
    namespace_receivers: &[String],
) -> bool {
    ts_observed_local_aliases_owner_with_mutation(
        observed,
        owner_names,
        changed_tokens,
        test,
        owner_is_method,
        namespace_receivers,
        true,
    )
}

fn ts_observed_local_aliases_owner_with_mutation(
    observed: &str,
    owner_names: &[&str],
    changed_tokens: &[String],
    test: &TypeScriptTest,
    owner_is_method: bool,
    namespace_receivers: &[String],
    reject_mutated_local: bool,
) -> bool {
    fn is_ident_byte(b: u8) -> bool {
        (b.is_ascii_alphanumeric() || !b.is_ascii()) || b == b'_' || b == b'$'
    }
    let ident = observed.trim();
    let ident_bytes = ident.as_bytes();
    let ident_is_bare = !ident_bytes.is_empty()
        && ((ident_bytes[0].is_ascii_alphabetic() || !ident_bytes[0].is_ascii())
            || ident_bytes[0] == b'_'
            || ident_bytes[0] == b'$')
        && ident_bytes.iter().all(|&b| is_ident_byte(b));
    if !ident_is_bare {
        return false;
    }
    // A local initialized with a cast can mention the owner only in an
    // erased method signature. Read the same calls as direct observations.
    let test_body = test.reach_body_text.as_deref().unwrap_or(&test.body_text);
    let body = test_body.as_bytes();
    let mut search_from = 0;
    while let Some(pos) = test_body
        .get(search_from..)
        .and_then(|rest| rest.find(ident))
    {
        let abs = search_from + pos;
        let before_ok = abs == 0 || !is_ident_byte(body[abs - 1]);
        let after = abs + ident.len();
        let after_ok = after >= body.len() || !is_ident_byte(body[after]);
        if before_ok && after_ok {
            let mut i = after;
            while i < body.len() && body[i].is_ascii_whitespace() {
                i += 1;
            }
            // A single `=`: reject `==` / `===` / `=>`.
            if i < body.len() && body[i] == b'=' && body.get(i + 1) != Some(&b'=') {
                let rhs_start = i + 1;
                // #18185: read the whole initializer (it may span lines).
                let (rhs, rhs_complete) =
                    super::exact_actual_guard::initializer_extent(&test_body[rhs_start..]);
                // RIPR-SPEC-0243 rules 6 and 7, plus the #7507/#7813
                // bare-call owner exception: the same whole-identifier
                // test, over the owner name and its alias-rename locals
                // (in code, not in a string or comment). Member segments
                // credit only method owners; a bare-call owner needs a
                // bare occurrence or an owner-module namespace call.
                let rhs_code = ts_mask_literals_and_comments(rhs);
                // #18185: a local initialized from a collapsing projection of
                // the owner (`const ok = f(total) > 0`) does not hold the
                // value, whichever disjunct would otherwise confirm it: a
                // changed token in the initializer must not re-credit it.
                let collapsing = super::exact_actual_guard::initializer_is_lossy_around_owner(
                    rhs,
                    rhs_complete,
                    owner_names,
                );
                if !collapsing
                    && (ts_masked_observes_owner(
                        &rhs_code,
                        owner_names,
                        owner_is_method,
                        namespace_receivers,
                    ) || changed_tokens
                        .iter()
                        .any(|tok| ts_references_identifier(rhs, tok)))
                {
                    // #7497: a local the test rewrites or escapes observes
                    // the test's own write, so the one-hop credit stays
                    // unavailable. The scan runs here — after the
                    // owner-initialized assignment matched — so a bare
                    // observed identifier with no such assignment never
                    // pays the mutation-scan cost.
                    return !reject_mutated_local || !ts_test_local_is_mutated(test, ident);
                }
            }
        }
        search_from = after.max(abs + 1);
    }
    false
}

/// Shared owner-name observation for the value guard and the one-hop alias
/// initializer (#7507, #7813, #7815). Method owners still match member
/// segments; bare-call owners require a bare occurrence or an owner-module
/// namespace call. Typeof-consumed occurrences are not value witnesses.
fn ts_masked_observes_owner(
    masked: &str,
    owner_names: &[&str],
    owner_is_method: bool,
    namespace_receivers: &[String],
) -> bool {
    let masked = ts_mask_typeof_consumed_owner_names(
        masked,
        owner_names,
        owner_is_method,
        namespace_receivers,
    );
    if owner_is_method {
        owner_names
            .iter()
            .any(|name| ts_references_identifier(&masked, name))
    } else {
        owner_names
            .iter()
            .any(|name| ts_observed_bare_reference(&masked, name))
            || owner_names
                .iter()
                .any(|name| ts_observed_namespaced_owner_call(&masked, name, namespace_receivers))
    }
}

/// `true` when `text` contains `ident` as a whole identifier: the characters
/// on both sides of the occurrence are not `[A-Za-z0-9_$]` (RIPR-SPEC-0243
/// rule 6). A member segment counts for method owners (`c.total(`
/// references `total`). For a bare-call owner the value and alias guards
/// use [`ts_observed_bare_reference`] instead (#7507, #7813), so
/// `helper.price(` is not an observation of `export function price`.
/// `address` does not reference `add`. An empty `ident` never matches.
pub(crate) fn ts_references_identifier(text: &str, ident: &str) -> bool {
    // JavaScript identifiers may hold non-ASCII letters, so the boundary
    // check reads whole characters, not bytes.
    fn is_ident_char(c: char) -> bool {
        crate::analysis::is_name_letter(c) || c == '_' || c == '$'
    }
    if ident.is_empty() {
        return false;
    }
    text.match_indices(ident).any(|(at, _)| {
        let before_ok = text
            .get(..at)
            .and_then(|before| before.chars().next_back())
            .is_none_or(|c| !is_ident_char(c));
        let after_ok = text
            .get(at + ident.len()..)
            .and_then(|after| after.chars().next())
            .is_none_or(|c| !is_ident_char(c));
        before_ok && after_ok
    })
}

/// `true` when `text` contains `ident` as a BARE identifier reference:
/// whole-identifier boundaries (as in [`ts_references_identifier`]) AND not
/// a member segment (`helper.cost` does not reference the owner `cost`;
/// #7507). The member check skips optional-chain (`?.`) and non-null
/// (`!.`) punctuation as well as plain `.`, with optional whitespace
/// between the punctuation and the name.
pub(crate) fn ts_observed_bare_reference(text: &str, ident: &str) -> bool {
    fn is_ident_char(c: char) -> bool {
        crate::analysis::is_name_letter(c) || c == '_' || c == '$'
    }
    if ident.is_empty() {
        return false;
    }
    text.match_indices(ident).any(|(at, _)| {
        let before_ok = text
            .get(..at)
            .and_then(|before| before.chars().next_back())
            .is_none_or(|c| !is_ident_char(c));
        let after_ok = text
            .get(at + ident.len()..)
            .and_then(|after| after.chars().next())
            .is_none_or(|c| !is_ident_char(c));
        if !(before_ok && after_ok) {
            return false;
        }
        // Member segment: the name is preceded (after trimming spaces) by
        // `.`, `?.`, or `!.`.
        let before = text.get(..at).unwrap_or_default().trim_end();
        let member = before.ends_with('.') && !before.ends_with("...")
            || before.ends_with("?.")
            || before.ends_with("!.");
        !member
    })
}

/// `true` when the masked observed expression calls the owner through a
/// namespace receiver bound to the owner's own module (`ns.price(`,
/// `ns?.price(`, `ns!.price(`; #7507). Any other receiver's same-named member
/// is a different function and never confirms.
fn ts_observed_namespaced_owner_call(
    masked_observed: &str,
    owner_name: &str,
    receivers: &[String],
) -> bool {
    if owner_name.is_empty() || receivers.is_empty() {
        return false;
    }
    receivers.iter().any(|receiver| {
        [".", "?.", "!."].iter().any(|punct| {
            let needle = format!("{receiver}{punct}{owner_name}(");
            masked_observed
                .match_indices(needle.as_str())
                .any(|(at, _)| {
                    // Only a member dot reaching the receiver across
                    // optional whitespace disqualifies (`other.ns(`,
                    // `other. ns(`): keywords and values before a gap
                    // (`await ns.price(150)`, `return ns.price(...)`)
                    // still leave genuine namespace calls, since only dots
                    // continue member access.
                    let mut back = masked_observed[..at].chars().rev();
                    match back.next() {
                        None => true,
                        Some('.') => false,
                        Some(c) if crate::analysis::is_name_letter(c) || c == '_' || c == '$' => {
                            false
                        }
                        Some(c) if !c.is_whitespace() => true,
                        Some(_) => !matches!(back.find(|c| !c.is_whitespace()), Some('.')),
                    }
                })
        })
    })
}
/// Blank owner-name occurrences that are the operand of `typeof`
/// (`typeof cost`, `typeof(cost)`, `typeof ns.price`; #7507, #7815). A type
/// string is not the changed value, but a later non-typeof occurrence in
/// the same expression still can be. Identifiers that merely start with
/// `typeof` (`typeofprice`) are not the operator. Receiver-qualified
/// operands mask only the owner segment, and only when a later matcher
/// would otherwise treat that same operand as a value witness: a
/// namespace receiver for bare-call owners, or an identifier receiver
/// chain for method owners.
fn ts_mask_typeof_consumed_owner_names(
    masked_observed: &str,
    owner_names: &[&str],
    owner_is_method: bool,
    namespace_receivers: &[String],
) -> String {
    fn is_ident_char(c: char) -> bool {
        crate::analysis::is_name_letter(c) || c == '_' || c == '$'
    }
    fn first_ident(s: &str) -> Option<&str> {
        let mut end = 0usize;
        for (i, c) in s.char_indices() {
            if is_ident_char(c) {
                end = i + c.len_utf8();
            } else {
                break;
            }
        }
        (end > 0).then_some(&s[..end])
    }
    fn member_punct(s: &str) -> Option<&str> {
        if s.starts_with("?.") {
            Some("?.")
        } else if s.starts_with("!.") {
            Some("!.")
        } else if s.starts_with("...") {
            None
        } else if s.starts_with('.') {
            Some(".")
        } else {
            None
        }
    }
    fn owner_name_len(s: &str, owner_names: &[&str]) -> Option<usize> {
        owner_names.iter().copied().find_map(|name| {
            if name.is_empty() {
                return None;
            }
            s.strip_prefix(name).and_then(|tail| {
                tail.chars()
                    .next()
                    .is_none_or(|c| !is_ident_char(c))
                    .then_some(name.len())
            })
        })
    }
    fn qualified_owner_span(
        inner: &str,
        owner_names: &[&str],
        owner_is_method: bool,
        namespace_receivers: &[String],
    ) -> Option<(usize, usize)> {
        let receiver = first_ident(inner)?;
        let after_recv = &inner[receiver.len()..];
        if owner_is_method {
            let mut cursor = after_recv;
            let mut last = None;
            loop {
                let punct = member_punct(cursor)?;
                cursor = &cursor[punct.len()..];
                let ident_start = inner.len() - cursor.len();
                let ident = first_ident(cursor)?;
                if owner_names.contains(&ident) {
                    last = Some((ident_start, ident.len()));
                }
                cursor = &cursor[ident.len()..];
                if member_punct(cursor).is_none() {
                    break;
                }
            }
            last
        } else if namespace_receivers.iter().any(|name| name == receiver) {
            let punct = member_punct(after_recv)?;
            let after_punct = &after_recv[punct.len()..];
            let name_len = owner_name_len(after_punct, owner_names)?;
            Some((receiver.len() + punct.len(), name_len))
        } else {
            None
        }
    }
    let mut out = masked_observed.to_string();
    let mut from = 0usize;
    while let Some(rel) = out[from..].find("typeof") {
        let at = from + rel;
        let before_ok = out[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !is_ident_char(c));
        let after_ok = out[at + "typeof".len()..]
            .chars()
            .next()
            .is_none_or(|c| !is_ident_char(c));
        if !before_ok || !after_ok {
            from = at + "typeof".len();
            continue;
        }
        let after_kw = at + "typeof".len();
        let consumed = {
            let rest = &out[after_kw..];
            let trimmed = rest.trim_start();
            let leading_ws = rest.len() - trimmed.len();
            let (inner, extra) = trimmed
                .strip_prefix('(')
                .map(|after_paren| {
                    let inner = after_paren.trim_start();
                    (inner, 1 + (after_paren.len() - inner.len()))
                })
                .unwrap_or((trimmed, 0));
            let inner_at = after_kw + leading_ws + extra;
            owner_name_len(inner, owner_names)
                .map(|name_len| (inner_at, name_len))
                .or_else(|| {
                    qualified_owner_span(inner, owner_names, owner_is_method, namespace_receivers)
                        .map(|(rel, len)| (inner_at + rel, len))
                })
        };
        if let Some((name_at, name_len)) = consumed {
            out.replace_range(name_at..name_at + name_len, &" ".repeat(name_len));
            from = name_at + name_len;
        } else {
            from = after_kw;
        }
    }
    out
}
/// `text` with string-literal contents, template-literal text, regular
/// expression literals and comments replaced by spaces, so an identifier
/// search sees only code. Template `${...}` interpolations stay code. Quotes,
/// backticks and regex slashes are kept, so a masked literal still separates
/// the identifiers around it. A `/` opens a regex literal where an operand is
/// expected (at the start, or after an operator or opening punctuation);
/// elsewhere it is division.
///
/// The answer depends on the text alone, and one test body is asked for once
/// per owner, import and gate, so a run keeps it (#11613).
pub(crate) fn ts_mask_literals_and_comments(text: &str) -> String {
    super::related_tests::run_cached_mask(text, ts_mask_literals_and_comments_uncached)
}

fn ts_mask_literals_and_comments_uncached(text: &str) -> String {
    let prepared = super::literal_mask::prepare(text, None);
    ts_mask_lexically(
        &prepared.code,
        !prepared.regex_known,
        &prepared.operand_ends,
    )
}

/// [`ts_mask_literals_and_comments`] with one space per masked byte rather
/// than per character, so an offset found in the mask is the same place in
/// `text` even past a masked `'日'`.
pub(super) fn ts_mask_keeping_byte_offsets(text: &str) -> String {
    super::module_value_reads::byte_preserving_mask(text, &ts_mask_literals_and_comments(text))
}

/// Preserve the parser's syntax kind: identical bytes can mean JSX code in
/// `.tsx` and a type assertion followed by a regex literal in `.ts`.
pub(crate) fn ts_mask_literals_and_comments_for_source_type(
    text: &str,
    source_type: SourceType,
) -> String {
    let prepared = super::literal_mask::prepare(text, Some(source_type));
    ts_mask_lexically(
        &prepared.code,
        !prepared.regex_known,
        &prepared.operand_ends,
    )
}

/// [`ts_mask_literals_and_comments`] with every `/` read as division, so a
/// regex-versus-division misjudgement cannot hide code from a scan that also
/// runs on this mask. A real regex literal holding a quote can misread the rest
/// of its line here; callers require agreement of both masks.
pub(crate) fn ts_mask_literals_and_comments_division_only(text: &str) -> String {
    ts_mask_lexically(text, false, &std::collections::BTreeSet::new())
}

fn ts_mask_lexically(
    text: &str,
    regex_allowed: bool,
    operand_ends: &std::collections::BTreeSet<usize>,
) -> String {
    fn next_char(
        chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
        offset: &mut usize,
    ) -> Option<char> {
        let c = chars.next()?;
        *offset += c.len_utf8();
        Some(c)
    }
    #[derive(Clone, Copy)]
    enum Mode {
        Code,
        Quote(char),
        Template,
        Regex { in_class: bool },
        RegexFlags,
        LineComment,
        BlockComment,
    }
    // Keywords after which an operand (so a regex) follows; a property
    // name with the same spelling (`x.return`) is not a keyword.
    const OPERAND_KEYWORDS: [&str; 12] = [
        "return",
        "typeof",
        "void",
        "delete",
        "in",
        "instanceof",
        "new",
        "throw",
        "case",
        "yield",
        "await",
        "of",
    ];
    // Keywords that take a string operand (`x as 'p'`, `from 'p'`) though a
    // `/` after them is not a regex; a quote after any other word is JSX text.
    // Member modifiers (`async 'k'() {}`, `private 'k' = 1`) take a quoted key.
    const STRING_OPERAND_KEYWORDS: [&str; 23] = [
        "async",
        "public",
        "private",
        "protected",
        "readonly",
        "override",
        "accessor",
        "abstract",
        "declare",
        "as",
        "is",
        "module",
        "static",
        "get",
        "set",
        "satisfies",
        "extends",
        "from",
        "import",
        "export",
        "default",
        "else",
        "do",
    ];
    fn is_word_char(c: char) -> bool {
        crate::analysis::is_name_letter(c) || c == '_' || c == '$'
    }
    fn operand_expected(prev: Option<char>, word: &str, word_after_dot: bool) -> bool {
        match prev {
            None => true,
            Some(c) if is_word_char(c) => !word_after_dot && OPERAND_KEYWORDS.contains(&word),
            Some(c) => "(,=:[!&|?{};+-*%<>~^".contains(c),
        }
    }
    fn string_expected(prev: Option<char>, word: &str, word_after_dot: bool, spread: bool) -> bool {
        operand_expected(prev, word, word_after_dot)
            || spread
            || (prev.is_some_and(is_word_char)
                && !word_after_dot
                && STRING_OPERAND_KEYWORDS.contains(&word))
    }
    let mut out = String::with_capacity(text.len());
    let mut mode = Mode::Code;
    // The last non-whitespace code character, to tell a regex from division.
    let mut prev: Option<char> = None;
    // The identifier or keyword that `prev` ends, and whether a `.` precedes
    // it (a member name).
    let mut word = String::new();
    let mut word_after_dot = false;
    let mut after_space = false;
    // Consecutive `.` ending at `prev`: three is a spread (`[...'p']`), while
    // a sentence's `.` in JSX text (`Hi. "Bye {p(1)}`) is not.
    let mut dots = 0usize;
    // `++`/`--` that directly follows an operand is postfix, so a `/` after
    // it is division (`i++ / 2`), never a regex start.
    let mut postfix_op = false;
    let mut op_after_operand = false;
    // A `!` that directly follows an operand is a non-null assertion
    // (`n! / 2`), so a `/` after it is division too (#7483).
    let mut postfix_not = false;
    // One entry per open `(`: whether it opens an `if`/`while`/`for`/`with`
    // head. The `)` that closes such a head ends a condition, not an operand,
    // so a `/` right after it opens a regex (`if (a) /x/.test(s)`), while
    // `(a + b) / 2` stays division (#16244).
    let mut paren_heads: Vec<bool> = Vec::new();
    let mut control_close = false;
    // One entry per open `${`: the brace depth inside that interpolation.
    let mut interpolations: Vec<usize> = Vec::new();
    let mut chars = text.chars().peekable();
    let mut source_offset = 0usize;
    while let Some(c) = next_char(&mut chars, &mut source_offset) {
        let at = source_offset - c.len_utf8();
        if let Mode::RegexFlags = mode {
            if c.is_ascii_alphabetic() {
                out.push(' ');
                continue;
            }
            mode = Mode::Code;
        }
        match mode {
            Mode::Code => {
                match c {
                    // A string literal starts only where an operand is
                    // expected; after a word or `)` a quote is JSX text
                    // (`<b>Don't {p(1)}</b>`) and stays code.
                    '\'' | '"' if string_expected(prev, &word, word_after_dot, dots >= 3) => {
                        mode = Mode::Quote(c);
                        out.push(c);
                    }
                    '`' => {
                        mode = Mode::Template;
                        out.push(c);
                    }
                    '/' if chars.peek() == Some(&'/') => {
                        next_char(&mut chars, &mut source_offset);
                        mode = Mode::LineComment;
                        out.push_str("  ");
                    }
                    '/' if chars.peek() == Some(&'*') => {
                        next_char(&mut chars, &mut source_offset);
                        mode = Mode::BlockComment;
                        out.push_str("  ");
                    }
                    '/' if regex_allowed
                        && !postfix_op
                        && !postfix_not
                        && (control_close || operand_expected(prev, &word, word_after_dot)) =>
                    {
                        mode = Mode::Regex { in_class: false };
                        out.push(c);
                    }
                    '{' => {
                        if let Some(depth) = interpolations.last_mut() {
                            *depth += 1;
                        }
                        out.push(c);
                    }
                    '}' => {
                        match interpolations.last_mut() {
                            Some(0) => {
                                interpolations.pop();
                                mode = Mode::Template;
                            }
                            Some(depth) => *depth -= 1,
                            None => {}
                        }
                        out.push(c);
                    }
                    _ => out.push(c),
                }
                // A comment is whitespace: it keeps the lexical context
                // before it, so `f(/* c */ 'p')` still opens a string.
                if matches!(mode, Mode::LineComment | Mode::BlockComment) {
                    after_space = true;
                    continue;
                }
                if c == '(' {
                    paren_heads.push(
                        !word_after_dot && matches!(word.as_str(), "if" | "while" | "for" | "with"),
                    );
                } else if c == ')' {
                    control_close = paren_heads.pop().unwrap_or(false);
                } else if !c.is_whitespace() {
                    control_close = false;
                }
                if c == '!' {
                    postfix_not = (postfix_not && prev == Some('!'))
                        || !operand_expected(prev, &word, word_after_dot);
                } else if !c.is_whitespace() {
                    postfix_not = false;
                }
                if (c == '+' || c == '-') && !after_space && prev == Some(c) {
                    postfix_op = op_after_operand && !postfix_op;
                } else {
                    if c == '+' || c == '-' {
                        op_after_operand = !operand_expected(prev, &word, word_after_dot);
                    }
                    if !c.is_whitespace() {
                        postfix_op = false;
                    }
                }
                if is_word_char(c) {
                    // Whitespace ends a word: `x as` is two words.
                    if !prev.is_some_and(is_word_char) || after_space {
                        word.clear();
                        word_after_dot = prev == Some('.');
                    }
                    word.push(c);
                } else if !c.is_whitespace() {
                    word.clear();
                }
                if c == '.' {
                    dots = if prev == Some('.') && !after_space {
                        dots + 1
                    } else {
                        1
                    };
                } else if !c.is_whitespace() {
                    dots = 0;
                }
                after_space = c.is_whitespace();
                if !after_space {
                    prev = Some(c);
                }
            }
            Mode::Quote(quote) => {
                if c == '\\' {
                    next_char(&mut chars, &mut source_offset);
                    out.push_str("  ");
                } else if c == quote || c == '\n' {
                    mode = Mode::Code;
                    prev = Some(c);
                    out.push(c);
                } else {
                    out.push(' ');
                }
            }
            Mode::Template => {
                if c == '\\' {
                    next_char(&mut chars, &mut source_offset);
                    out.push_str("  ");
                } else if c == '`' {
                    mode = Mode::Code;
                    prev = Some(c);
                    out.push(c);
                } else if c == '$' && chars.peek() == Some(&'{') {
                    next_char(&mut chars, &mut source_offset);
                    interpolations.push(0);
                    mode = Mode::Code;
                    prev = Some('{');
                    out.push_str("${");
                } else if c == '\n' {
                    out.push('\n');
                } else {
                    out.push(' ');
                }
            }
            Mode::Regex { in_class } => {
                if c == '\\' {
                    next_char(&mut chars, &mut source_offset);
                    out.push_str("  ");
                } else if c == '\n' {
                    mode = Mode::Code;
                    out.push(c);
                } else if c == '/' && !in_class {
                    mode = Mode::RegexFlags;
                    prev = Some(c);
                    out.push(c);
                } else {
                    if c == '[' {
                        mode = Mode::Regex { in_class: true };
                    } else if c == ']' {
                        mode = Mode::Regex { in_class: false };
                    }
                    out.push(' ');
                }
            }
            // Handled before the match: flags are masked, then code resumes.
            Mode::RegexFlags => out.push(c),
            Mode::LineComment => {
                // ECMAScript line comments end at all four LineTerminators.
                if matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                    mode = Mode::Code;
                    out.push(c);
                } else {
                    out.push(' ');
                }
            }
            Mode::BlockComment => {
                if c == '*' && chars.peek() == Some(&'/') {
                    next_char(&mut chars, &mut source_offset);
                    mode = Mode::Code;
                    out.push_str("  ");
                } else if matches!(c, '\n' | '\r') {
                    // Keep line structure: consumers count lines in the
                    // masked text against the source (#18312).
                    out.push(c);
                } else {
                    out.push(' ');
                }
            }
        }
        if operand_ends.contains(&at) {
            mode = Mode::Code;
            prev = Some(')');
            control_close = false;
            word.clear();
            word_after_dot = false;
            after_space = false;
            dots = 0;
            postfix_op = false;
            op_after_operand = false;
            postfix_not = false;
        }
    }
    out
}

/// The owner's source lines, line `owner.start_line + i` at index `i`. Read
/// from the text the owner was parsed from, so committed-history analysis
/// sees the committed owner, not the worktree; the worktree file is the
/// fallback when the owner carries no source.
pub(crate) fn owner_source_lines(
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<Vec<String>> {
    if let Some(text) = owner.source_text.as_deref() {
        return Some(text.lines().map(str::to_string).collect());
    }
    let source = super::bounded_read::normalize_crlf(super::read_source_text(
        &workspace_root?.join(&owner.file),
    )?);
    Some(
        source
            .lines()
            .skip(owner.start_line.saturating_sub(1))
            .take(owner.end_line.saturating_sub(owner.start_line) + 1)
            .map(str::to_string)
            .collect(),
    )
}

/// Whether the owner starts and ends on `line`.
fn is_one_line_owner(line: usize, owner: &TypeScriptOwner) -> bool {
    owner.start_line == line && owner.end_line == line
}

/// Whether the owner is one line and only returns ([`one_line_sole_return`]):
/// its return is the first statement and runs for every call.
pub(crate) fn one_line_owner_only_returns(
    line: usize,
    owner: &TypeScriptOwner,
    lines: &[String],
) -> bool {
    is_one_line_owner(line, owner)
        && lines
            .first()
            .is_some_and(|text| one_line_sole_return(text).is_some())
}

/// Whether the edit of this line can be judged as one comparison by running
/// both versions (#22299): it leaves the signature alone, and the text from the
/// first to the last changed character holds no arm, statement, brace or, beside
/// other text, `&&` or `||`. There a test could see a second edit instead. That
/// text is read twice: as code alone, and with its literals, because an edit from
/// `"old"` to `"new"` is a second edit too.
fn edits_one_comparison(line: usize, old: &str, new: &str, owner: &TypeScriptOwner) -> bool {
    let signature_is_kept = if is_one_line_owner(line, owner) {
        one_line_sole_return(old)
            .zip(one_line_sole_return(new))
            .is_some_and(|((old, _), (new, _))| old == new)
    } else {
        line != owner.start_line
    };
    // A comment or a template that goes on below the line stays as written.
    let text = |line: &str| {
        super::committed_snapshot::blank_comments(line).unwrap_or_else(|| line.to_string())
    };
    signature_is_kept
        && changes_one_comparison(&text(old), &text(new))
        && changes_one_comparison(
            &ts_mask_literals_and_comments(old),
            &ts_mask_literals_and_comments(new),
        )
}

/// The reading of one spelling of the line for [`edits_one_comparison`].
fn changes_one_comparison(old: &str, new: &str) -> bool {
    let head = |a: &str, b: &str| {
        a.chars()
            .zip(b.chars())
            .take_while(|(a, b)| a == b)
            .map(|(a, _)| a.len_utf8())
            .sum::<usize>()
    };
    let start = head(old, new);
    // The marks of code are looked for outside the literals: `s === ';'`.
    let code = [old, new].map(ts_mask_keeping_byte_offsets);
    let (old, new) = (&old[start..], &new[start..]);
    let backwards = |text: &str| text.chars().rev().collect::<String>();
    let kept = head(&backwards(old), &backwards(new));
    code.iter().all(|code| {
        let Some(changed) = code.get(start..code.len().saturating_sub(kept)) else {
            return false;
        };
        !changed.contains(['?', '{', '}', ';'])
            && (!changed.contains(['&', '|'])
                || changed.chars().all(|ch| matches!(ch, '&' | '|' | ' ')))
            && !changed
                .split(|ch: char| !ch.is_alphanumeric() && ch != '_' && ch != '$')
                .any(|word| word == "return")
    })
}

/// The old and new expression of a changed one-line `return <expression>;` at
/// the owner's own function level, when the owner can be evaluated on its
/// call arguments: it declares parameters, never reassigns one, and opens no
/// nested function before the return. Shared by RIPR-SPEC-0243 rule 18 and
/// the `toBeCloseTo` tolerance pin.
pub(crate) fn plain_changed_return<'t>(
    line: usize,
    line_text: &'t str,
    old_line_text: Option<&'t str>,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<(&'t str, &'t str)> {
    let (Some(old_line_text), Some(_)) = (old_line_text, workspace_root) else {
        return None;
    };
    let (old_expression, new_expression) = if is_one_line_owner(line, owner) {
        // The parameters are the ones the current source declares.
        let (old_head, old) = one_line_sole_return(old_line_text)?;
        let (head, new) = one_line_sole_return(line_text)?;
        (old_head == head).then_some((old, new))?
    } else {
        (
            returned_line_expression(old_line_text)?,
            returned_line_expression(line_text)?,
        )
    };
    evaluable_return_lines(line, owner, workspace_root)?;
    Some((old_expression, new_expression))
}

/// The owner's source lines and the 0-based index of the changed `line` when
/// a returned expression there can be evaluated on the call arguments: the
/// owner declares parameters, never reassigns one, and opens no nested
/// function before the changed line.
pub(crate) fn evaluable_return_lines(
    line: usize,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<(Vec<String>, usize)> {
    if owner.arity.is_none() || owner.params.is_empty() {
        return None;
    }
    // An earlier statement may rebind a parameter, so the call arguments
    // would not be the values the returned expression reads.
    let lines = owner_source_lines(owner, workspace_root)?;
    let changed = line.checked_sub(owner.start_line)?;
    let body_text: String = lines
        .iter()
        .enumerate()
        .filter(|(index, _)| *index > 0 && *index != changed)
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if owner
        .params
        .iter()
        .any(|param| identifier_written_in(&body_text, param))
    {
        return None;
    }
    // The changed return must sit at the owner's own function level: inside a
    // nested function its parameters can shadow the owner's.
    let before_return: String = lines
        .iter()
        .take(changed)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    // Drop the signature: only what follows the owner's opening brace can
    // open a nested function.
    let before_return = before_return
        .split_once('{')
        .map_or(String::new(), |(_, rest)| rest.to_string());
    if before_return.contains("=>")
        || before_return.contains("function")
        || before_return.lines().any(nested_method_head)
    {
        return None;
    }
    Some((lines, changed))
}

/// The old and new returned expression of the changed line for the
/// unexercised-change check: a complete one-line `return <expression>;`, or
/// the statement-level expression of a multi-line `return` (or the one
/// property value of a returned object literal) that holds the changed line
/// (#12380). Only withdraws credit; never used to grant it.
fn changed_return_expressions(
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<(String, String)> {
    if let Some((old, new)) =
        plain_changed_return(line, line_text, old_line_text, owner, workspace_root)
    {
        return Some((old.to_string(), new.to_string()));
    }
    let (Some(old_line_text), Some(_)) = (old_line_text, workspace_root) else {
        return None;
    };
    let (lines, changed) = evaluable_return_lines(line, owner, workspace_root)?;
    changed_return::changed_multiline_return_expressions(
        &owner.file,
        &lines,
        changed,
        old_line_text,
    )
}

/// Whether the test file names `name` anywhere outside its test bodies (a
/// hook, a describe-level binding or a file-level helper); `None` when the file
/// cannot be read or a body cannot be blanked unambiguously. Unlike
/// [`test_file_names_owner_only_in_test_bodies`] it tolerates ordinary
/// statements outside the tests (a shared instance, a fixture definition): it
/// only asks whether the owner is called there.
fn test_file_names_owner_outside_test_bodies(
    test: &TypeScriptTest,
    sibling_tests: &[TypeScriptTest],
    name: &str,
    root: &Path,
) -> Option<bool> {
    // The test bodies come from the analyzed snapshot, so the file text is
    // read from the same one (a committed-history diff reads HEAD).
    let file_text = super::bounded_read::normalize_crlf(super::decode_source_bytes(
        crate::analysis::committed_source::read_source_bytes(root, &test.file).ok()??,
    )?);
    let bodies: Vec<&str> = sibling_tests
        .iter()
        .filter(|sibling| sibling.file == test.file && !sibling.body_text.is_empty())
        .map(TypeScriptTest::file_body)
        .collect();
    // Blanking a body that occurs twice would also blank its copy outside
    // the tests, hiding a call there; refuse instead.
    if file_text.matches(test.file_body()).count() != 1 {
        return None;
    }
    // #20787: blanked once per file and body set, not once per test.
    let source = blanked_bodies::blanked_test_file(&test.file, &file_text, &bodies, false)?;
    Some(word_occurrences(&source, name) > 0)
}

/// Whether every call that can move the owner's state is one the rule reads
/// (#10850). A hook, a describe-level binding or a file-level helper that names
/// the owner can seed state this test body does not show, and a sibling test of
/// the file that calls the owner but is not itself a related candidate could
/// share an instance, so either leaves the existing verdict.
fn state_update_calls_are_all_seen(
    test: &TypeScriptTest,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> bool {
    let Some(root) = workspace_root else {
        return false;
    };
    if test_file_names_owner_outside_test_bodies(test, all_tests, &owner.name, root) != Some(false)
    {
        return false;
    }
    all_tests
        .iter()
        .filter(|sibling| {
            sibling.file == test.file && word_occurrences(&sibling.body_text, &owner.name) > 0
        })
        .all(|sibling| {
            candidates.iter().any(|candidate| {
                candidate.test.file == sibling.file && candidate.test.line == sibling.line
            })
        })
}

/// The plain receivers of every `<receiver>.<owner_name>(` call in `observed`.
pub(crate) fn instance_call_receivers(observed: &str, owner_name: &str) -> Vec<String> {
    observed
        .match_indices(owner_name)
        .filter_map(|(at, _)| {
            let before = observed.get(..at)?;
            before
                .trim_end()
                .ends_with('.')
                .then(|| receiver_before_dot(before))
        })
        .filter(|receiver| !receiver.is_empty())
        .collect()
}

/// The old and new operand of a changed compound assignment to returned state
/// (#10850), when the owner declares parameters and never rebinds one, so the
/// operand reads the call's arguments.
pub(crate) fn returned_state_operands<'t>(
    line_text: &'t str,
    old_line_text: Option<&'t str>,
    owner: &TypeScriptOwner,
) -> Option<(&'t str, &'t str)> {
    if owner.arity.is_none() || owner.params.is_empty() {
        return None;
    }
    let source = owner.source_text.as_deref()?;
    if owner
        .params
        .iter()
        .any(|param| identifier_written_in(source, param))
    {
        return None;
    }
    returned_state_guard::ts_returned_state_operands(owner, line_text, old_line_text)
}

/// #20152: the function nested in `owner` that holds the changed `line`.
/// `None` on the owner's own lines.
fn ts_changed_line_callback(
    line: usize,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<NestedCallback> {
    let source = owner_source_lines(owner, workspace_root)?.join("\n");
    let changed = line.checked_sub(owner.start_line)?;
    changed_line_callback(&owner.file, &source, changed, &owner.params)
}

/// #20152: how the related tests are shown to leave the changed callback
/// unrun: every tested call gives its receiver too few elements, or the owner
/// returns the `.map` itself and every strong assertion expects `[]`.
fn ts_callback_unrun(context: &TsPostLadderContext<'_>) -> Option<TsCallbackUnrun> {
    let callback = ts_changed_line_callback(context.line, context.owner, context.workspace_root)?;
    if callback.empty_result_means_unrun()
        && let Some(only_strong) = ts_every_strong_assertion_expects_empty(context)
    {
        return Some(if only_strong {
            TsCallbackUnrun::EveryAssertionExpectsEmpty
        } else {
            TsCallbackUnrun::StrongAssertionsExpectEmpty
        });
    }
    let calls = super::rounding_mode_guard::enumerated_call_arguments(
        context.owner,
        context.candidates,
        context.all_tests,
        context.alias_map,
        context.workspace_root,
    )?;
    (!calls.is_empty()
        && calls
            .iter()
            .all(|arguments| callback.runs(&context.owner.file, arguments) == Some(false)))
    .then_some(TsCallbackUnrun::EveryCallTooShort)
}

/// #20152: what the related tests show about the callback holding the
/// changed line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TsCallbackUnrun {
    /// Every tested call gives the iterated array too few elements.
    EveryCallTooShort,
    /// Every assertion of the related tests is a strong one expecting `[]`.
    EveryAssertionExpectsEmpty,
    /// Every strong assertion expects `[]`, and a looser assertion may still
    /// run the callback, so "never run" is not shown.
    StrongAssertionsExpectEmpty,
}

impl TsCallbackUnrun {
    fn missing(self, owner: &str) -> String {
        match self {
            Self::EveryCallTooShort => format!(
                "The change to `{owner}` sits inside a callback that the related tests never run: every related test call leaves the array it iterates too short to call it. The assertion passes without the changed line running. Add a case whose input leaves an element for the callback, and assert on what it produces."
            ),
            Self::EveryAssertionExpectsEmpty => format!(
                "The change to `{owner}` sits inside a callback that the related tests never run: every strong assertion on it expects the empty array `.map` returns. The assertion passes without the changed line running. Add a case whose input leaves an element for the callback, and assert on what it produces."
            ),
            Self::StrongAssertionsExpectEmpty => format!(
                "The change to `{owner}` sits inside a callback, and every exact assertion on `{owner}` expects the empty array `.map` returns, so none of them runs the changed line. A looser related assertion may run it without pinning what the callback produces. Make that check exact, or add a case whose input leaves an element for the callback and assert on what it produces."
            ),
        }
    }
}

/// `Some` when every strong assertion of the oracle-eligible related tests
/// deeply compares one whole owner call with `[]`, and there is at least one.
/// The value says whether those tests hold no looser assertion besides.
fn ts_every_strong_assertion_expects_empty(context: &TsPostLadderContext<'_>) -> Option<bool> {
    let owner = context.owner;
    let mut seen = false;
    let mut only_strong = true;
    for candidate in context
        .candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let receivers = unshadowed_owner_namespace_receivers(
            candidate.test,
            owner,
            context.alias_map,
            context.workspace_root,
        );
        let names =
            ts_owner_call_names(candidate, owner, context.alias_map, context.workspace_root);
        for assertion in &candidate.test.assertions {
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank() {
                only_strong = false;
                continue;
            }
            let empty = matches!(assertion.matcher.as_str(), "toEqual" | "toStrictEqual")
                && assertion
                    .expected_value_or_variant
                    .as_deref()
                    .is_some_and(|expected| expected.trim() == "[]")
                && ts_observed_owner_call_arguments(
                    candidate.test,
                    assertion,
                    &names,
                    owner,
                    &receivers,
                )
                .is_some();
            if !empty {
                return None;
            }
            seen = true;
        }
    }
    seen.then_some(only_strong)
}

/// Whether the changed `return` at `line` runs for every call of a plain,
/// synchronous owner: nothing between the signature and the return branches,
/// returns or throws early, and the owner is neither `async` nor a generator.
/// Rule 18 only withdraws credit, so it does not need this; the
/// `toBeCloseTo` pin grants credit, and an early `return` for the asserted
/// input would leave the changed line unexecuted on both versions.
pub(crate) fn changed_return_runs_unconditionally(
    line: usize,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> bool {
    let Some(lines) = owner_source_lines(owner, workspace_root) else {
        return false;
    };
    if one_line_owner_only_returns(line, owner, &lines) {
        return true;
    }
    let Some(changed) = line.checked_sub(owner.start_line) else {
        return false;
    };
    // #20152: the first `{` below can be a callback's brace, and a line inside
    // a nested function is not the owner's own `return`.
    if ts_changed_line_callback(line, owner, workspace_root).is_some() {
        return false;
    }
    let head = lines
        .iter()
        .take(changed)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    let masked = ts_mask_literals_and_comments(&head);
    let Some((signature, prefix)) = masked.split_once('{') else {
        return false;
    };
    let word = |text: &str, name: &str| {
        text.split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
            .any(|token| token == name)
    };
    !(word(signature, "async")
        || signature.contains('*')
        || prefix.contains('{')
        || [
            "if", "else", "switch", "case", "for", "while", "do", "try", "catch", "return",
            "throw", "break", "continue", "yield",
        ]
        .iter()
        .any(|keyword| word(prefix, keyword)))
}

/// RIPR-SPEC-0243 rule 18: the changed single-line `return <expression>;`
/// is shown unexercised when EVERY strong assertion of every oracle-eligible
/// related test observes owner calls whose arguments are all literals and on
/// which the old and the new expression evaluate to the same value. Such an
/// assertion passes on both versions, so crediting it would be a false
/// discriminator (a clamp's untouched lower arm, a ternary's other branch).
/// Fail-closed toward the existing verdict: any assertion, call or argument
/// the evaluator cannot decide, any parameter reassignment in the owner
/// (except inside a leading nullish guard that every asserted call skips,
/// #18981), or
/// any mock / class-pin credit leaves the finding as it was, so this check
/// can only withdraw credit, never add it.
#[allow(
    clippy::too_many_arguments,
    reason = "structurally distinct finding inputs; bundling them would allocate"
)]
pub(crate) fn ts_returned_expression_unexercised(
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    other_credit_present: bool,
    single_line_replacement: bool,
) -> bool {
    if other_credit_present {
        return false;
    }
    // #10850: a changed compound assignment to returned state (`this.total +=
    // amount` to `+= amount * 2`) is judged on its operand. The state
    // accumulates across calls, so every owner call in a test must be one of
    // the evaluated assertions' calls.
    let plain = changed_return_expressions(line, line_text, old_line_text, owner, workspace_root);
    // #18981: an owner that writes parameters only inside leading nullish
    // guards is read on calls that skip every guard.
    let guarded = match plain {
        Some(_) => None,
        None => nullish_param_guard::guarded_one_line_return(
            line,
            line_text,
            old_line_text,
            owner,
            workspace_root,
        ),
    };
    let state_operands = match (&plain, &guarded) {
        (None, None) => returned_state_operands(line_text, old_line_text, owner),
        _ => None,
    };
    let mut guarded_params = Vec::new();
    let Some((old_expression, new_expression)) = plain
        .or_else(|| {
            guarded.map(|(old, new, guards)| {
                guarded_params = guards;
                (old, new)
            })
        })
        .or_else(|| state_operands.map(|(old, new)| (old.to_string(), new.to_string())))
    else {
        return false;
    };
    // #11034: the synthetic input grid need never separate an identity
    // edit. For an isolated plain return, compare the actual numeric
    // results instead. Keep the ordinary rule for state updates. A dropped
    // literal zero term stays outside, as RIPR-SPEC-0248 leaves it.
    let numeric_identity = single_line_replacement
        && state_operands.is_none()
        && super::infection_shape::edits_identity_operand(&old_expression, &new_expression)
        && !super::infection_shape::drops_zero_term(&old_expression, &new_expression)
        && old_line_text.and_then(returned_line_expression).is_some()
        && returned_line_expression(line_text).is_some()
        && changed_return_runs_unconditionally(line, owner, workspace_root)
        && super::returned_value_witness::changed_return_is_first_statement(
            line,
            owner,
            workspace_root,
        )
        && owner.source_text.as_deref().is_some_and(|source| {
            super::guard_entry_guard::parameter_defaults(source, &owner.params)
                .is_some_and(|defaults| !defaults.contains(&true))
        });
    // A global function such as Math.abs may be shadowed by the module.
    // Admit only flat arithmetic here, without calls or grouping.
    if numeric_identity && (old_expression.contains('(') || new_expression.contains('(')) {
        return false;
    }
    // #12296: `String(...)` / `JSON.stringify(...)` fold as the built-in
    // globals only; a rebinding anywhere in the owner's file refuses.
    let mentions_conversion = |text: &str| {
        text.split(|c: char| !(crate::analysis::is_name_letter(c) || matches!(c, '_' | '$')))
            .any(|token| token == "String" || token == "JSON")
    };
    if (mentions_conversion(&old_expression) || mentions_conversion(&new_expression))
        && !workspace_root
            .and_then(|root| super::read_source_text(&root.join(&owner.file)))
            .map(super::bounded_read::normalize_crlf)
            .is_some_and(|source| literal_eval::conversion_globals_unshadowed(&source))
    {
        return false;
    }
    // Only this additional probe requires the isolated module. For other
    // contexts retain rule 18's existing literal grid and its verdict.
    let floor_separates = single_line_replacement
        && state_operands.is_none()
        && old_line_text.and_then(returned_line_expression) == Some(old_expression.as_str())
        && returned_line_expression(line_text) == Some(new_expression.as_str())
        && literal_eval::separating_floor_parameter(
            &owner.file,
            &old_expression,
            &new_expression,
            &owner.params,
        )
        .is_some_and(|param| {
            workspace_root.is_some_and(|root| {
                literal_eval::isolated_floor_return(root, owner, param, line_text, candidates)
            })
        });
    let mut evaluated = false;
    for candidate in candidates {
        if !candidate.relation.uses_oracle() {
            continue;
        }
        if local_identifier_declared_in_test_body(&candidate.test.body_text, &owner.name) {
            return false;
        }
        if state_operands.is_some()
            && !state_update_calls_are_all_seen(
                candidate.test,
                candidates,
                all_tests,
                owner,
                workspace_root,
            )
        {
            return false;
        }
        let mut receivers =
            unshadowed_owner_namespace_receivers(candidate.test, owner, alias_map, workspace_root);
        for assertion in &candidate.test.assertions {
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank() {
                continue;
            }
            let Some(observed) = assertion.observed_expression.as_deref() else {
                return false;
            };
            // #21629: an assertion comparing a literal with that same
            // literal always passes, so it neither discriminates the change
            // nor makes it undecidable. A test that can fail some other way
            // (an assertion count, a `throw`) may rely on it and keeps it.
            if always_passes(candidate.test, assertion, observed) {
                continue;
            }
            // A partial read may hide another call that returns -0.
            if numeric_identity
                && !observed_is_one_owner_call_spelling(observed, &owner.name, &receivers)
            {
                return false;
            }
            if state_operands.is_some() {
                // A state update is read through an instance (`cart.add(0)`),
                // not a namespace import. The whole-body call count below
                // rejects a call on a receiver this reading cannot name.
                receivers.extend(instance_call_receivers(observed, &owner.name));
            }
            let mut argument_lists = owner_call_arguments(observed, &owner.name, &receivers);
            if argument_lists.is_empty()
                && let Some((arguments, _)) = ts_observed_local_owner_call_arguments(
                    candidate.test,
                    assertion,
                    &owner.name,
                    &receivers,
                )
            {
                argument_lists.push(arguments);
            }
            if argument_lists.is_empty() {
                return false;
            }
            // Only direct owner calls may make up the observed value: any
            // other call (`g(2)` that itself calls the owner) is opaque.
            let builtin_boolean = observed.contains("Boolean")
                && names_only_owner_calls(observed, &owner.name, &receivers)
                && workspace_root
                    .and_then(|root| super::read_source_text(&root.join(&candidate.test.file)))
                    .is_some_and(|source| {
                        super::version_run::keeps_builtin_boolean(&candidate.test.file, &source)
                    });
            // A comment (`// max(n, 0)`) calls nothing.
            let code = ts_mask_literals_and_comments(observed);
            if observed_has_other_call(&code, &owner.name, builtin_boolean) {
                return false;
            }
            if floor_separates
                && let [arguments] = argument_lists.as_slice()
                && observed_is_one_owner_call_spelling(observed, &owner.name, &receivers)
            {
                if !literal_eval::return_expression_numbers(
                    &owner.file,
                    &old_expression,
                    &new_expression,
                    &owner.params,
                    arguments,
                )
                .is_some_and(|(old, new)| old.to_bits() == new.to_bits())
                {
                    return false;
                }
                evaluated = true;
                continue;
            }
            if state_operands.is_some() {
                let masked_body = ts_mask_literals_and_comments(&candidate.test.body_text);
                let owner_calls = masked_body
                    .match_indices(owner.name.as_str())
                    .filter(|(at, _)| {
                        // Every mention counts, not only `name(`: a bound,
                        // extracted or destructured method value can move the
                        // state without that syntax, so it must stay unequal
                        // to the asserted calls and keep the verdict.
                        !masked_body[..*at].chars().next_back().is_some_and(|c| {
                            crate::analysis::is_name_letter(c) || matches!(c, '_' | '$')
                        })
                    })
                    .count();
                let asserted_calls: usize = candidate
                    .test
                    .assertions
                    .iter()
                    .filter(|assertion| {
                        assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                    })
                    .filter_map(|assertion| assertion.observed_expression.as_deref())
                    .map(|observed| owner_call_arguments(observed, &owner.name, &receivers).len())
                    .sum();
                if owner_calls != asserted_calls {
                    return false;
                }
            }
            for arguments in argument_lists {
                if !nullish_param_guard::arguments_skip_guards(&arguments, &guarded_params) {
                    return false;
                }
                let agree = if numeric_identity {
                    if arguments
                        .iter()
                        .any(|arg| signed_numeric_expected_value(arg).is_none())
                    {
                        return false;
                    }
                    literal_eval::return_expression_numbers(
                        &owner.file,
                        &old_expression,
                        &new_expression,
                        &owner.params,
                        &arguments,
                    )
                    .is_some_and(|(old, new)| old.to_bits() == new.to_bits())
                } else {
                    literal_eval::return_expressions_agree_over_arrays(
                        &owner.file,
                        &old_expression,
                        &new_expression,
                        &owner.params,
                        &arguments,
                    ) == Some(true)
                };
                if !agree {
                    return false;
                }
                evaluated = true;
            }
        }
    }
    evaluated
}

// ── Input-class witness (#15285) ────────────────────────────────────────────
//
// Some edits differ only for one named input class: `??` -> `||` only for a
// falsy non-nullish operand, a dropped `.trim()` only for whitespace-padded
// input, a changed destructured default only when the field is omitted, and
// an added `|| d` / `?? d` fallback only when its operand is falsy / nullish.
// An exact oracle on other inputs passes on both versions, so `Exposed`
// requires a related strong assertion whose owner call supplies that class.
// Anything unparseable keeps `witnessed == false` for a detected shape
// (fail closed); undetected shapes keep the ladder result.

#[derive(Clone, Debug, PartialEq, Eq)]
enum TsInputClassKind {
    JoinSeparator(join_separator::Change),
    FalsyNonNullish,
    WhitespacePadded,
    OmittedDestructuredField {
        field: String,
    },
    /// A fallback added to (or removed from) an operand: `x` <-> `x || d`
    /// differs only when `x` is falsy (nullish included), `x` <-> `x ?? d`
    /// only when it is nullish. `operand` is the source text of `x`;
    /// `accessed` is true when it reads a field or position (`opts.name`,
    /// `parts[1]`) rather than a bare binding.
    AddedFallback {
        nullish_only: bool,
        operand: String,
        accessed: bool,
        /// The fallback's own text (`d`), so the advice does not name an
        /// input whose value equals it.
        fallback: String,
        /// The owner writes or rebinds the operand's base before the read,
        /// so no call argument is read as reaching it.
        rebound: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TsInputClassTarget {
    /// Position of the call argument feeding the changed operand, when known.
    index: Option<usize>,
    /// Object field of that argument the operand reads, when it reads one.
    field: Option<String>,
    /// Array position of that argument the operand reads, when it reads one.
    position: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TsInputClassChange {
    kind: TsInputClassKind,
    target: TsInputClassTarget,
    /// The change removed `?.trim()`, whose semantics also differ for
    /// `null`/`undefined` inputs (old result `undefined`, new result the
    /// input itself), so those literals also witness it.
    optional_trim: bool,
}

impl TsInputClassChange {
    fn limitation(&self, owner_name: &str) -> String {
        let (class, example) = match &self.kind {
            TsInputClassKind::JoinSeparator(change) => return change.limitation(owner_name),
            TsInputClassKind::FalsyNonNullish => (
                "a falsy non-nullish operand (\"\", 0, or false)",
                "an empty string, 0, or false",
            ),
            TsInputClassKind::WhitespacePadded => (
                "a whitespace-padded string",
                "a string with leading or trailing whitespace",
            ),
            TsInputClassKind::OmittedDestructuredField { field } => {
                return format!(
                    "The change to `{owner_name}` only differs when the destructured field `{field}` is omitted, and no related test calls `{owner_name}` without supplying `{field}`; an exact assertion on a call that supplies it passes on both versions. Add a call that omits `{field}`."
                );
            }
            TsInputClassKind::AddedFallback {
                nullish_only,
                operand,
                fallback,
                rebound,
                ..
            } => {
                let operand = ts_fallback_operand_display(operand);
                let class = if *nullish_only {
                    "null or undefined"
                } else {
                    "missing or falsy (undefined, null, \"\", 0, or false)"
                };
                if *rebound {
                    return format!(
                        "The change to `{owner_name}` only differs when `{operand}` is {class}, but `{owner_name}` writes or rebinds `{operand}` before the fallback reads it, so ripr cannot read which call input reaches it, and the related assertion is not established to tell the versions apart."
                    );
                }
                let example = if *nullish_only {
                    "null or undefined".to_string()
                } else {
                    // An input equal to the fallback (`kv[1] || ''` with an
                    // empty `kv[1]`) gives the same result on both versions.
                    let fallback = fallback.trim();
                    let classes: Vec<&str> = [
                        ("missing", false),
                        ("empty", matches!(fallback, "''" | "\"\"" | "``")),
                        ("0", fallback == "0"),
                        ("false", fallback == "false"),
                    ]
                    .iter()
                    .filter(|(_, same)| !same)
                    .map(|(class, _)| *class)
                    .collect();
                    match classes.as_slice() {
                        [] => String::new(),
                        [only] => (*only).to_string(),
                        [rest @ .., last] => format!("{}, or {last}", rest.join(", ")),
                    }
                };
                return format!(
                    "The change to `{owner_name}` only differs when `{operand}` is {class}, and ripr does not see a related test call `{owner_name}` with an input that makes it so; the related assertion is not established to tell the versions apart. Add a call whose input leaves `{operand}` {example}."
                );
            }
        };
        format!(
            "The change to `{owner_name}` only differs for {class}, and no related test calls `{owner_name}` with {example}; an exact assertion on the tested inputs passes on both versions. Add a call with {example}."
        )
    }

    /// Whether one tested owner-call argument list supplies the input class.
    fn supplied_by(
        &self,
        arguments: &[String],
        assertion: &TypeScriptAssertion,
        test: &TypeScriptTest,
    ) -> bool {
        let Some(index) = self.target.index else {
            return false;
        };
        if let TsInputClassKind::JoinSeparator(change) = &self.kind {
            return change.witnessed(arguments, index, assertion, test);
        }
        if let TsInputClassKind::OmittedDestructuredField { field } = &self.kind {
            let Some(argument) = arguments.get(index) else {
                return true;
            };
            let argument = argument.trim();
            let Some(inner) = argument
                .strip_prefix('{')
                .and_then(|rest| rest.strip_suffix('}'))
            else {
                return false;
            };
            let Some(entries) = balanced_call_arguments(&format!("{inner})")) else {
                return false;
            };
            return entries.iter().all(|entry| {
                let head = entry.split_once(':').map_or(entry.as_str(), |(key, _)| key);
                head.trim().trim_matches(['"', '\'']) != field.as_str()
            }) || entries.iter().any(|entry| {
                let Some((key, value)) = entry.split_once(':') else {
                    return false;
                };
                key.trim().trim_matches(['"', '\'']) == field.as_str()
                    && value.trim() == "undefined"
            });
        }
        if let TsInputClassKind::AddedFallback {
            nullish_only,
            accessed,
            ..
        } = &self.kind
        {
            // An omitted argument is not a witness: a parameter default
            // (not recorded on the owner) would replace it on both versions.
            let Some(argument) = arguments.get(index) else {
                return false;
            };
            if ts_input_class_literal_unreadable(argument, &self.target) {
                return false;
            }
            return match ts_input_class_nested_value(argument, &self.target) {
                Some(value) => match value.trim() {
                    "null" => true,
                    // `void 0` reaches a field or position read as is, but
                    // a bare binding may carry a default that absorbs it,
                    // exactly like an omitted argument.
                    "void 0" => *accessed,
                    // `undefined` and `NaN` are globals a test may shadow
                    // (`const undefined = 1`); `null` and the literals
                    // below cannot be.
                    "undefined" | "NaN" => false,
                    _ => !nullish_only && ts_is_falsy_non_nullish_literal(&value),
                },
                None => *accessed && ts_input_class_slot_absent(argument, &self.target),
            };
        }
        let Some(argument) = arguments.get(index) else {
            return false;
        };
        let Some(value) = ts_input_class_nested_value(argument, &self.target) else {
            return false;
        };
        match &self.kind {
            TsInputClassKind::FalsyNonNullish => ts_is_falsy_non_nullish_literal(&value),
            TsInputClassKind::WhitespacePadded => {
                ts_is_padded_string_literal(&value)
                    || (self.optional_trim && matches!(value.trim(), "null" | "undefined"))
            }
            TsInputClassKind::OmittedDestructuredField { .. }
            | TsInputClassKind::JoinSeparator(_)
            | TsInputClassKind::AddedFallback { .. } => false,
        }
    }
}

/// Whether an object or array literal `argument` has an entry that can
/// change what the target's field or position holds without naming it as a
/// plain `key: value` / positional value: a spread (which can add, shift or
/// override entries), and for a field also a computed key, an accessor
/// (`get name() {}`) or an `async` / generator method. Comments are masked,
/// so one placed before a spread cannot hide it. A non-literal argument is
/// not read here (the value readers already refuse it).
fn ts_input_class_literal_unreadable(argument: &str, target: &TsInputClassTarget) -> bool {
    if target.field.is_none() && target.position.is_none() {
        return false;
    }
    // A `__proto__` entry (bare or quoted) sets the prototype, so a field the
    // literal does not own can still read a value through it. An escape
    // (`'na\u006de'`, `'__pr\u006fto__'`) can spell either key without its
    // text, so any backslash makes the keys unreadable too. A comment
    // (`{ /* note */ name: 'Bob' }`) stays in the raw key head the readers
    // compare, so any comment opener makes them unreadable as well.
    // A template literal can nest another (`${`a, b`}`), whose commas the
    // raw entry splitter reads as separators, so entries are unreadable.
    if argument.contains('`') {
        return true;
    }
    if target.field.is_some()
        && ["__proto__", "\\", "/*", "//"]
            .iter()
            .any(|marker| argument.contains(marker))
    {
        return true;
    }
    let masked = ts_mask_literals_and_comments(argument.trim());
    let masked = masked.trim();
    let Some(inner) = masked
        .strip_prefix(['{', '['])
        .and_then(|rest| rest.strip_suffix(['}', ']']))
    else {
        return false;
    };
    let Some(entries) = balanced_call_arguments(&format!("{inner})")) else {
        return true;
    };
    // For a field, every entry must be a plain `key: value` with an
    // identifier, quoted or numeric key: a shorthand (`{ name }`) or a method
    // (`name() {}`) defines a key whose value the readers do not see, and
    // may override an earlier entry.
    let plain_key_value = |entry: &str| {
        entry.split_once(':').is_some_and(|(head, _)| {
            let head = head.trim();
            // A numeric key must already be the property name it defines:
            // `0x10`, `1e1` or `010` name `16`, `10` and `8`.
            let canonical_number = !head.starts_with(|ch: char| ch.is_ascii_digit())
                || (head.chars().all(|ch| ch.is_ascii_digit())
                    && (head == "0" || !head.starts_with('0')));
            !head.is_empty()
                && canonical_number
                && (head
                    .chars()
                    .all(|ch| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$'))
                    || (head.len() >= 2
                        && ((head.starts_with('"') && head.ends_with('"'))
                            || (head.starts_with('\'') && head.ends_with('\'')))))
        })
    };
    if target.field.is_some() {
        let original = argument.trim();
        let Some(inner) = original
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        else {
            return false;
        };
        if !inner.trim().is_empty() {
            let Some(original_entries) = balanced_call_arguments(&format!("{inner})")) else {
                return true;
            };
            if !original_entries.iter().all(|entry| plain_key_value(entry)) {
                return true;
            }
        }
    }
    entries.iter().any(|entry| {
        let entry = entry.trim();
        entry.starts_with("...")
            || (target.field.is_some()
                && (entry.starts_with('[')
                    || entry.starts_with('*')
                    || ["get", "set", "async"].iter().any(|keyword| {
                        entry
                            .strip_prefix(keyword)
                            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
                    })))
    })
}

/// Whether a literal `argument` provably has no value at the target's field
/// or position, so the operand reads `undefined`: an object literal without
/// the key, or an array literal shorter than the position. A spread, a
/// computed key, an accessor, or a non-literal argument is unreadable.
fn ts_input_class_slot_absent(argument: &str, target: &TsInputClassTarget) -> bool {
    // An object literal inherits `Object.prototype`, so a missing own key
    // with one of its names still reads a non-nullish value.
    const OBJECT_PROTOTYPE_MEMBERS: [&str; 12] = [
        "constructor",
        "hasOwnProperty",
        "isPrototypeOf",
        "propertyIsEnumerable",
        "toLocaleString",
        "toString",
        "valueOf",
        "__proto__",
        "__defineGetter__",
        "__defineSetter__",
        "__lookupGetter__",
        "__lookupSetter__",
    ];
    if target
        .field
        .as_deref()
        .is_some_and(|field| OBJECT_PROTOTYPE_MEMBERS.contains(&field))
    {
        return false;
    }
    let argument = argument.trim();
    let entries_of = |open: char, close: char| -> Option<Vec<String>> {
        let inner = argument.strip_prefix(open)?.strip_suffix(close)?;
        if inner.trim().is_empty() {
            return Some(Vec::new());
        }
        let entries = balanced_call_arguments(&format!("{inner})"))?;
        (!entries
            .iter()
            .any(|entry| entry.trim().starts_with("...") || entry.trim().starts_with('[')))
        .then_some(entries)
    };
    if let Some(field) = &target.field {
        return entries_of('{', '}').is_some_and(|entries| {
            entries.iter().all(|entry| {
                let head = entry.split_once(':').map_or(entry.as_str(), |(key, _)| key);
                // A method shorthand (`sep() {}`) names its key before `(`.
                let head = head.split_once('(').map_or(head, |(key, _)| key);
                head.trim().trim_matches(['"', '\'']) != field.as_str()
            })
        });
    }
    if let Some(position) = target.position {
        return entries_of('[', ']').is_some_and(|entries| entries.len() <= position);
    }
    false
}

/// The value of `argument` at the target's field/position, or the argument
/// itself for a plain parameter read.
fn ts_input_class_nested_value(argument: &str, target: &TsInputClassTarget) -> Option<String> {
    let argument = argument.trim();
    if let Some(field) = &target.field {
        let inner = argument.strip_prefix('{')?.strip_suffix('}')?;
        let entries = balanced_call_arguments(&format!("{inner})"))?;
        // A spread entry can override the named field with an unreadable
        // value; fail closed instead of reading the first entry.
        if entries.iter().any(|entry| entry.trim().starts_with("...")) {
            return None;
        }
        // Later entries override earlier ones in an object literal.
        return entries.iter().rev().find_map(|entry| {
            let (key, value) = entry.split_once(':')?;
            (key.trim().trim_matches(['"', '\'']) == field.as_str())
                .then(|| value.trim().to_string())
        });
    }
    if let Some(position) = target.position {
        let inner = argument.strip_prefix('[')?.strip_suffix(']')?;
        let entries = balanced_call_arguments(&format!("{inner})"))?;
        return entries.get(position).map(|value| value.trim().to_string());
    }
    Some(argument.to_string())
}

fn ts_is_falsy_non_nullish_literal(value: &str) -> bool {
    let value = value.trim();
    if matches!(value, "\"\"" | "''" | "``" | "false" | "NaN" | "0n") {
        return true;
    }
    // A plain zero in any spelling (`0`, `-0`, `0.0`, `00`).
    let digits = value.strip_prefix('-').unwrap_or(value);
    !digits.is_empty()
        && digits.chars().all(|ch| ch.is_ascii_digit() || ch == '.')
        && digits.chars().any(|ch| ch.is_ascii_digit())
        && digits.replace('.', "").chars().all(|ch| ch == '0')
}

fn ts_is_padded_string_literal(value: &str) -> bool {
    let value = value.trim();
    let bytes = value.as_bytes();
    if bytes.len() < 2 {
        return false;
    }
    let quote = bytes[0];
    if !matches!(quote, b'"' | b'\'' | b'`') || bytes[bytes.len() - 1] != quote {
        return false;
    }
    if quote == b'`' && value.contains("${") {
        return false;
    }
    let inner = &value[1..value.len() - 1];
    if inner.is_empty() {
        return false;
    }
    // Whitespace written as an escape (`\t`, `\n`, `\r`, `\u0020`,
    // `\x09`, ...) pads the value exactly like a literal space.
    if inner.trim() != inner {
        return true;
    }
    let decoded = ts_decode_simple_escapes(inner);
    decoded.trim() != decoded
}

/// Decode simple whitespace escapes in a string-literal body; any other
/// escape keeps its backslash so non-whitespace content is untouched.
fn ts_decode_simple_escapes(inner: &str) -> String {
    let bytes = inner.as_bytes();
    let mut out = String::with_capacity(inner.len());
    let mut at = 0usize;
    while at < bytes.len() {
        if bytes[at] == b'\\' && at + 1 < bytes.len() {
            match bytes[at + 1] {
                b'\\' => {
                    out.push('\\');
                    at += 2;
                    continue;
                }
                b't' => {
                    out.push('\t');
                    at += 2;
                    continue;
                }
                b'n' => {
                    out.push('\n');
                    at += 2;
                    continue;
                }
                b'r' => {
                    out.push('\r');
                    at += 2;
                    continue;
                }
                b'u' | b'x' => {
                    let digits = if bytes[at + 1] == b'u' { 4 } else { 2 };
                    let hex = inner.get(at + 2..at + 2 + digits);
                    if let Some(hex) = hex
                        && let Ok(code) = u32::from_str_radix(hex, 16)
                        && let Some(ch) = char::from_u32(code)
                        && ch.is_whitespace()
                    {
                        out.push(ch);
                        at += 2 + digits;
                        continue;
                    }
                }
                _ => {}
            }
        }
        let ch_len = inner[at..].chars().next().map_or(1, char::len_utf8);
        out.push_str(&inner[at..at + ch_len]);
        at += ch_len;
    }
    out
}

/// The call-argument target read by the trailing operand of `text` (the
/// expression before a changed operator or `.trim()`).
fn ts_input_class_target(text: &str, owner: &TypeScriptOwner) -> Option<TsInputClassTarget> {
    // Find the cut on the masked text so punctuation inside literals or
    // comments cannot become the cut point.
    let masked = ts_mask_keeping_byte_offsets(text);
    let cut = masked.rfind(['(', ',', ';']).map_or(0, |at| at + 1);
    let mut tail = text.get(cut..)?.trim();
    for keyword in ["return ", "await ", "typeof ", "yield "] {
        if let Some(rest) = tail.strip_prefix(keyword) {
            tail = rest.trim_start();
        }
    }
    tail = tail.trim_start_matches(['(', '!']);
    // A trailing operand after a binary `+` is the operand the changed
    // operator or `.trim()` reads (`a.trim() + text.trim()` reads `text`).
    if let Some(plus) = tail.rfind(" + ") {
        let after = &tail[plus + 3..];
        if !after.contains('(') {
            tail = after.trim_start();
        }
    }
    let base_end = tail
        .find(|ch: char| !(crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$')))
        .unwrap_or(tail.len());
    let base = &tail[..base_end];
    if base.is_empty()
        || !base.starts_with(|ch: char| ch.is_alphabetic() || matches!(ch, '_' | '$'))
    {
        return None;
    }
    let mut field = None;
    let mut position = None;
    let rest = tail[base_end..].trim_start();
    if let Some(after_dot) = rest.strip_prefix('.').or_else(|| rest.strip_prefix("?.")) {
        let prop_end = after_dot
            .find(|ch: char| !(crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$')))
            .unwrap_or(after_dot.len());
        if prop_end > 0 {
            field = Some(after_dot[..prop_end].to_string());
        }
    } else if let Some(after_close) = rest
        .strip_prefix('[')
        .and_then(|after_open| after_open.strip_suffix(']'))
    {
        let key = after_close.trim();
        if let Ok(at) = key.parse::<usize>() {
            position = Some(at);
        } else {
            field = Some(key.trim_matches(['"', '\'']).to_string());
        }
    }
    let mut index = owner.params.iter().position(|param| param == base);
    if index.is_none()
        && owner.params.is_empty()
        && field.is_none()
        && position.is_none()
        && rest.is_empty()
    {
        // A bare non-parameter name with no recorded parameters is a
        // destructured field of the first argument (`{ sep }` style owners).
        index = Some(0);
        field = Some(base.to_string());
    }
    Some(TsInputClassTarget {
        index,
        field,
        position,
    })
}

/// Replace the characters at char position `at` (length `len`) in `text`.
fn ts_replace_char_span(text: &str, at: usize, len: usize, replacement: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    for (index, ch) in text.chars().enumerate() {
        if index < at || index >= at + len {
            out.push(ch);
        } else if index == at {
            out.push_str(replacement);
        }
    }
    Some(out)
}

/// Remove the characters at char position `at` (length `len`) in `text`.
fn ts_remove_char_span(text: &str, at: usize, len: usize) -> Option<String> {
    ts_replace_char_span(text, at, len, "")
}

/// Char position of `needle` in `masked` (literals blanked) at or after
/// `char_from`, mapped back to the original text by char count, so
/// operators inside strings never match.
fn ts_masked_find_from(masked: &str, needle: &str, char_from: usize) -> Option<usize> {
    let tail: String = masked.chars().skip(char_from).collect();
    tail.find(needle)
        .map(|byte_at| char_from + tail[..byte_at].chars().count())
}

/// Detect the #15285 input-class shapes `old_line` -> `new_line`.
fn ts_input_class_change(
    old_line: &str,
    new_line: &str,
    owner: &TypeScriptOwner,
) -> Option<TsInputClassChange> {
    let (old_trim, new_trim) = (old_line.trim(), new_line.trim());
    // `??` <-> `||` as the only change. Every occurrence is tried: an
    // unchanged operator earlier in the line must not hide the edited one.
    for (from, to) in [("??", "||"), ("||", "??")] {
        let masked = ts_mask_literals_and_comments(old_trim);
        let mut search_from = 0usize;
        while let Some(at) = ts_masked_find_from(&masked, from, search_from) {
            if ts_replace_char_span(old_trim, at, from.len(), to).as_deref() == Some(new_trim) {
                let operand_end = old_trim
                    .char_indices()
                    .nth(at)
                    .map_or(old_trim.len(), |(byte_at, _)| byte_at);
                return ts_input_class_target(&old_trim[..operand_end], owner).map(|target| {
                    TsInputClassChange {
                        kind: TsInputClassKind::FalsyNonNullish,
                        target,
                        optional_trim: false,
                    }
                });
            }
            search_from = at + from.len();
        }
    }
    // A dropped (or added) `.trim()` as the only change (all occurrences).
    for (with_trim, without_trim) in [(old_trim, new_trim), (new_trim, old_trim)] {
        let masked = ts_mask_literals_and_comments(with_trim);
        for needle in [".trim()", "?.trim()"] {
            let mut search_from = 0usize;
            while let Some(at) = ts_masked_find_from(&masked, needle, search_from) {
                if ts_remove_char_span(with_trim, at, needle.len()).as_deref() == Some(without_trim)
                {
                    let receiver_end = with_trim
                        .char_indices()
                        .nth(at)
                        .map_or(with_trim.len(), |(byte_at, _)| byte_at);
                    return ts_input_class_target(&with_trim[..receiver_end], owner).map(
                        |target| TsInputClassChange {
                            kind: TsInputClassKind::WhitespacePadded,
                            target,
                            optional_trim: needle.starts_with('?'),
                        },
                    );
                }
                search_from = at + needle.len();
            }
        }
    }
    if let Some((index, change)) = join_separator::changed(old_line, new_line, owner) {
        return Some(TsInputClassChange {
            kind: TsInputClassKind::JoinSeparator(change),
            target: TsInputClassTarget {
                index: Some(index),
                field: None,
                position: None,
            },
            optional_trim: false,
        });
    }
    // A changed destructured default as the only change.
    ts_destructured_default_change(old_trim, new_trim, owner)
        // An added (or removed) `|| d` / `?? d` fallback as the only change.
        .or_else(|| ts_added_fallback_change(old_trim, new_trim, owner))
}

/// The added-fallback shape (#15285 case 4): one line is the other with a
/// single ` || <default>` or ` ?? <default>` removed, e.g.
/// `out[k] = kv[1]` <-> `out[k] = kv[1] || ''`.
///
/// The guarded operand is the expression before the operator, after any
/// assignment. Only a plain access path (`name`, `name.field`, `name[0]`,
/// `name['key']`) can be traced to a call argument; any other operand, and a
/// path whose base is not a parameter (`kv` above is a local), keeps
/// `index: None`, so no call is read as supplying the class (fail closed).
fn ts_added_fallback_change(
    old_line: &str,
    new_line: &str,
    owner: &TypeScriptOwner,
) -> Option<TsInputClassChange> {
    // #20455: an early-return `if` guard that only adds or drops a `&&` / `||`
    // operand is a boolean disjunct, not a value fallback such as `kv[1] || ''`.
    if ts_dropped_boolean_operand(old_line, new_line).is_some()
        && (super::probe_shape::typescript_if_condition(old_line).is_some()
            || super::probe_shape::typescript_if_condition(new_line).is_some())
    {
        return None;
    }
    // An arrow owner's text starts at the arrow, so its first line up to the
    // first `=>` is the owner's own arrow head.
    let owner_arrow_head = owner.source_text.as_deref().and_then(|source| {
        let first = source.lines().next()?;
        // The mask keeps the char count, not the byte length: find the
        // arrow by char index and cut the original text at that char.
        let masked: Vec<char> = ts_mask_literals_and_comments(first).chars().collect();
        let arrow = masked.windows(2).position(|pair| pair == ['=', '>'])?;
        let cut = first
            .char_indices()
            .nth(arrow + 2)
            .map_or(first.len(), |(at, _)| at);
        let head = first.get(..cut)?.trim();
        // Only an arrow owner's text opens with its own parameter list
        // (`(a) =>`, `<T>(a: T) =>`, `async (a) =>`, `a =>`); a function or
        // method owner's first `=>` belongs to a nested callback.
        let params = head.strip_prefix("async").map_or(head, str::trim_start);
        let bare_param = params
            .strip_suffix("=>")?
            .trim_end()
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$'));
        (params.starts_with(['(', '<']) || bare_param).then_some(head)
    });
    for (with, without) in [(new_line, old_line), (old_line, new_line)] {
        if with.chars().count() <= without.chars().count() {
            continue;
        }
        let masked: Vec<char> = ts_mask_literals_and_comments(with).chars().collect();
        let masked_text: String = masked.iter().collect();
        for operator in ["||", "??"] {
            let mut search_from = 0usize;
            while let Some(at) = ts_masked_find_from(&masked_text, operator, search_from) {
                search_from = at + operator.len();
                // `||=` / `??=` assign; they are not a fallback expression.
                if masked.get(at + operator.len()) == Some(&'=') {
                    continue;
                }
                let mut start = at;
                while start > 0 && masked[start - 1].is_whitespace() {
                    start -= 1;
                }
                // The default runs to the end of the enclosing expression.
                let mut end = at + operator.len();
                let mut depth = 0usize;
                while let Some(ch) = masked.get(end) {
                    match ch {
                        '(' | '[' | '{' => depth += 1,
                        ')' | ']' | '}' if depth == 0 => break,
                        ')' | ']' | '}' => depth -= 1,
                        ';' | ',' | ':' if depth == 0 => break,
                        // `||` / `??` bind tighter than a conditional, so a
                        // depth-zero `?` (not `??` or `?.`) ends the default.
                        '?' if depth == 0 => match masked.get(end + 1) {
                            Some('?') => {
                                end += 2;
                                continue;
                            }
                            Some('.') => {}
                            _ => break,
                        },
                        _ => {}
                    }
                    end += 1;
                }
                // Padding before the delimiter belongs to the line, not the
                // default (`{ name: name || 'anon' }`).
                while end > at + operator.len() && masked[end - 1].is_whitespace() {
                    end -= 1;
                }
                if ts_remove_char_span(with, start, end - start).as_deref() != Some(without) {
                    continue;
                }
                let default: String = with
                    .chars()
                    .skip(at + operator.len())
                    .take(end - at - operator.len())
                    .collect();
                if default.trim().is_empty() {
                    continue;
                }
                let before: String = with.chars().take(start).collect();
                let masked_before: String = masked.iter().take(start).collect();
                let operand = ts_fallback_operand(&before, &masked_before, owner_arrow_head);
                if operand.is_empty() {
                    return None;
                }
                // One access at most: a deeper path (`a.b.c`) reads through
                // a value the argument reader does not follow.
                let accesses = operand.chars().filter(|ch| matches!(ch, '.' | '[')).count();
                let simple = accesses <= 1
                    && operand.chars().all(|ch| {
                        crate::analysis::is_name_letter(ch)
                            || matches!(ch, '_' | '$' | '.' | '[' | ']' | '"' | '\'')
                    });
                // A subscript must be a literal index or quoted key: the
                // target reader would take `opts[key]` as the field `key`.
                let static_subscript = operand.split_once('[').is_none_or(|(_, rest)| {
                    let key = rest.trim_end_matches(']').trim();
                    (!key.is_empty() && key.chars().all(|ch| ch.is_ascii_digit()))
                        || (key.len() >= 2
                            && ((key.starts_with('"') && key.ends_with('"'))
                                || (key.starts_with('\'') && key.ends_with('\''))))
                });
                let base_end = operand
                    .find(|ch: char| {
                        !(crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$'))
                    })
                    .unwrap_or(operand.len());
                // The argument is the operand's value only while the owner
                // never rebinds it (`name = name.trim()`); without the owner
                // source that cannot be checked.
                let base = &operand[..base_end];
                let unreassigned = owner
                    .source_text
                    .as_deref()
                    .is_some_and(|source| !ts_operand_binding_unstable(source, base));
                // `a && (b || 'd')` evaluates the fallback only while the
                // guard is truthy, so the operand alone does not witness it.
                let operand_start = before.chars().count() - operand.chars().count();
                let guarded = ts_short_circuit_guarded(
                    &masked_before
                        .chars()
                        .take(operand_start)
                        .collect::<String>(),
                );
                let mut target = (simple && static_subscript && !guarded)
                    .then(|| ts_input_class_target(&operand, owner))
                    .flatten()
                    .unwrap_or(TsInputClassTarget {
                        index: None,
                        field: None,
                        position: None,
                    });
                // With no recorded parameters the target reader guesses a
                // destructured first-argument field named like the operand;
                // keep it only when the pattern binds that field as itself.
                // Only an operand read from a parameter is "rebound"; a body
                // local such as `kv` was never an argument.
                let rebound = !unreassigned && target.index.is_some();
                let guessed_field = owner.params.is_empty()
                    && target.field.as_deref() == Some(base)
                    && accesses == 0;
                if !unreassigned
                    || (guessed_field
                        && !owner
                            .source_text
                            .as_deref()
                            .is_some_and(|source| ts_destructures_field_as_itself(source, base)))
                {
                    target.index = None;
                }
                return Some(TsInputClassChange {
                    kind: TsInputClassKind::AddedFallback {
                        nullish_only: operator == "??",
                        operand,
                        accessed: accesses == 1,
                        fallback: default.trim().to_string(),
                        rebound,
                    },
                    target,
                    optional_trim: false,
                });
            }
        }
    }
    None
}

/// The fallback operand as the limitation names it. A nested callback's
/// operand keeps its arrow head for target reading (its parameter can shadow
/// an owner parameter), but the value the fallback tests is the arrow body:
/// `items.map((i) => i.name || 'none')` names `i.name`, not `(i) => i.name`
/// (#17028). Only a depth-zero `=>` is cut; an arrow inside a call argument
/// (`pick((x) => x).name`) is part of the operand's value.
fn ts_fallback_operand_display(operand: &str) -> &str {
    let masked: Vec<char> = ts_mask_literals_and_comments(operand).chars().collect();
    let mut depth = 0usize;
    let mut body_start = None;
    for (index, ch) in masked.iter().enumerate() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '>' if depth == 0 && index > 0 && masked[index - 1] == '=' => {
                body_start = Some(index + 1);
            }
            _ => {}
        }
    }
    let Some(body_start) = body_start else {
        return operand;
    };
    // The mask keeps the char count, so cut the original at that char.
    let cut = operand
        .char_indices()
        .nth(body_start)
        .map_or(operand.len(), |(at, _)| at);
    let body = operand[cut..].trim();
    if body.is_empty() { operand } else { body }
}

/// Whether the masked text before a fallback's operand ends in a
/// short-circuit operator (`&&`, `||`, `??`), optionally through grouping
/// parentheses: the fallback then runs only for some guard values, which a
/// witness on the operand alone does not supply.
fn ts_short_circuit_guarded(masked_prefix: &str) -> bool {
    let mut prefix = masked_prefix.trim_end();
    while let Some(rest) = prefix.strip_suffix('(') {
        prefix = rest.trim_end();
    }
    ["&&", "||", "??"].iter().any(|op| prefix.ends_with(op))
}

/// Where an owner's body starts in its masked text: after `=>` for an arrow
/// owner with a bare parameter (`name => ...`), else after the first
/// balanced `( ... )`, which is the parameter list. `None` when neither is
/// found.
fn ts_owner_body_start(masked: &[char]) -> Option<usize> {
    let arrow = masked.windows(2).position(|pair| pair == ['=', '>']);
    if let Some(arrow) = arrow {
        let head: String = masked[..arrow].iter().collect();
        let head = head.trim();
        let head = head
            .strip_prefix("async")
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .map_or(head, str::trim_start);
        if !head.is_empty()
            && head
                .chars()
                .all(|ch| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$'))
        {
            return Some(arrow + 2);
        }
    }
    let open = masked.iter().position(|ch| *ch == '(')?;
    ts_matching_close(masked, open).map(|close| close + 1)
}

/// The index of the bracket closing the one at `open`, by depth over all
/// bracket kinds.
fn ts_matching_close(masked: &[char], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, ch) in masked.iter().enumerate().skip(open) {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether the owner's body may give `name` a value other than the
/// argument before a fallback reads it, so the argument cannot witness the
/// operand. Fails closed: any of these counts, and an unreadable owner text
/// (no parameter list found) does too.
///
/// - a plain or compound assignment, `++` / `--`, or `for (name of ...)`;
/// - a write through a member (`name.field = ...`, `name[0]++`), `delete`,
///   or `Object.assign(name, ...)`-style mutation;
/// - a destructuring assignment target (`[name] = ...`, `({ name } = ...)`);
/// - a shadowing declaration: `let` / `const` / `var` / `function` /
///   `class`, a bare arrow parameter (`name => ...`), or a parameter of a
///   nested function, arrow, method or `catch` (`(name) => ...`).
fn ts_operand_binding_unstable(source: &str, name: &str) -> bool {
    if name.is_empty() {
        return true;
    }
    let masked: Vec<char> = ts_mask_literals_and_comments(source).chars().collect();
    let Some(from) = ts_owner_body_start(&masked) else {
        return true;
    };
    let name: Vec<char> = name.chars().collect();
    let ident = |ch: &char| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$');
    let next_text = |at: usize, take: usize| -> String {
        masked[at.min(masked.len())..]
            .iter()
            .skip_while(|ch| ch.is_whitespace())
            .take(take)
            .collect()
    };
    let writes = |after: &str| {
        const COMPOUND: [&str; 15] = [
            "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "**=", "<<=", ">>=", ">>>=", "&&=",
            "||=", "??=",
        ];
        (after.starts_with('=') && !after[1..].starts_with(['=', '>']))
            || after.starts_with("++")
            || after.starts_with("--")
            || COMPOUND.iter().any(|op| after.starts_with(op))
    };
    // A parameter default may write the operand before the body runs:
    // `(name, other = (name = 'Bob'))`. In the parameter list an occurrence
    // followed by `=` is a declaration with its own default only at paren
    // depth zero after `(`, `,`, `{`, `[` or a rename `:`, and only for the
    // first binding occurrence: once the operand is declared, any later write
    // (`{ name, other = [name = 'Bob'] }`) comes from another default.
    if let Some(open) = masked[..from].iter().position(|ch| *ch == '(') {
        let mut at = open + 1;
        let mut declared = false;
        while at + name.len() < from {
            let boundary = masked[at..at + name.len()] == name[..]
                && !masked
                    .get(at - 1)
                    .is_some_and(|prev| ident(prev) || *prev == '.')
                && !masked.get(at + name.len()).is_some_and(ident);
            let after = next_text(at + name.len(), 4);
            // A property key (`{ name: alias }`, `{ name?: T }`) binds nothing.
            let key = after.starts_with(':') || after.starts_with("?:");
            if boundary && !key && writes(&after) && declared {
                return true;
            }
            if boundary && !key {
                declared = true;
            }
            if boundary && !key && writes(&after) {
                let depth = masked[open + 1..at]
                    .iter()
                    .fold(0i32, |depth, ch| match ch {
                        '(' => depth + 1,
                        ')' => depth - 1,
                        _ => depth,
                    });
                let previous = masked[open..at]
                    .iter()
                    .rposition(|ch| !ch.is_whitespace())
                    .map(|index| open + index);
                // A `:` is a rename only after a plain key that follows `{`
                // or `,` (`{ a: name = 'x' }`), not a conditional's
                // (`other = c ? 'skip' : name = 'Bob'`).
                let rename = |colon: usize| {
                    let mut cursor = colon;
                    while cursor > open && masked[cursor - 1].is_whitespace() {
                        cursor -= 1;
                    }
                    let key_end = cursor;
                    while cursor > open && ident(&masked[cursor - 1]) {
                        cursor -= 1;
                    }
                    while cursor > open && masked[cursor - 1].is_whitespace() {
                        cursor -= 1;
                    }
                    cursor < key_end && cursor > open && matches!(masked[cursor - 1], '{' | ',')
                };
                // The innermost enclosing bracket: a `{` after `=>` or `)` is
                // a function body (`other = () => { name = 'Bob' }`), not a
                // destructuring pattern.
                let mut nesting = 0usize;
                let mut innermost = None;
                for index in (open + 1..at).rev() {
                    match masked[index] {
                        ')' | ']' | '}' => nesting += 1,
                        '(' | '[' | '{' if nesting > 0 => nesting -= 1,
                        '(' | '[' | '{' => {
                            innermost = Some(index);
                            break;
                        }
                        _ => {}
                    }
                }
                let in_body = innermost.is_some_and(|brace| {
                    masked[brace] == '{' && {
                        let head: String = masked[open..brace].iter().collect();
                        let head = head.trim_end();
                        head.ends_with("=>") || head.ends_with(')')
                    }
                });
                let declaration = !in_body
                    && match previous.map(|index| (index, masked[index])) {
                        Some((_, '(' | ',' | '{' | '[')) => true,
                        Some((colon, ':')) => rename(colon),
                        _ => false,
                    };
                if depth != 0 || !declaration {
                    return true;
                }
            }
            at += 1;
        }
    }
    let mut at = from;
    while at + name.len() <= masked.len() {
        if masked[at..at + name.len()] != name[..]
            || at
                .checked_sub(1)
                .and_then(|prev| masked.get(prev))
                .is_some_and(|prev| ident(prev) || *prev == '.')
            || masked.get(at + name.len()).is_some_and(ident)
        {
            at += 1;
            continue;
        }
        let end = at + name.len();
        let after = next_text(end, 4);
        let before: String = masked[..at]
            .iter()
            .rev()
            .skip_while(|ch| ch.is_whitespace())
            .take(16)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let previous_word: String = before
            .chars()
            .rev()
            .take_while(|ch| ch.is_alphanumeric())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        if writes(&after)
            || after.starts_with("=>")
            || before.ends_with("++")
            || before.ends_with("--")
            || ["let", "const", "var", "function", "class", "delete"]
                .contains(&previous_word.as_str())
            || ["of", "in"].iter().any(|word| {
                after
                    .strip_prefix(word)
                    .is_some_and(|rest| rest.starts_with(char::is_whitespace))
            })
            || [
                "assign(",
                "defineProperty(",
                "defineProperties(",
                "setPrototypeOf(",
            ]
            .iter()
            .any(|call| before.ends_with(call))
        {
            return true;
        }
        // A member chain ending in a write (`name.field = ...`).
        let mut cursor = end;
        loop {
            while masked.get(cursor).is_some_and(|ch| ch.is_whitespace()) {
                cursor += 1;
            }
            match masked.get(cursor) {
                Some('.') => {
                    cursor += 1;
                    // `opts. name` and `opts./* c */name` (comment masked).
                    while masked.get(cursor).is_some_and(|ch| ch.is_whitespace()) {
                        cursor += 1;
                    }
                    while masked.get(cursor).is_some_and(ident) {
                        cursor += 1;
                    }
                }
                Some('?') if masked.get(cursor + 1) == Some(&'.') => cursor += 2,
                Some('[') => match ts_matching_close(&masked, cursor) {
                    Some(close) => cursor = close + 1,
                    None => return true,
                },
                _ => break,
            }
        }
        if cursor > end && writes(&next_text(cursor, 4)) {
            return true;
        }
        // Every enclosing bracket: a destructuring pattern at any nesting
        // level that is assigned to (`[[name]] = ...`, `[(name)] = ...`), or
        // a parameter list of a nested function.
        let mut depth = 0usize;
        for open in (from..at).rev() {
            match masked[open] {
                ')' | ']' | '}' => depth += 1,
                '(' | '[' | '{' if depth > 0 => depth -= 1,
                opener @ ('(' | '[' | '{') => {
                    let Some(close) = ts_matching_close(&masked, open) else {
                        return true;
                    };
                    let following = next_text(close + 1, 2);
                    // An assigned pattern or parenthesized target:
                    // `[[name]] = ...`, `(name) = ...`.
                    if following.starts_with('=') && !following[1..].starts_with(['=', '>']) {
                        return true;
                    }
                    if opener != '(' {
                        continue;
                    }
                    let keyword: String = masked[from..open]
                        .iter()
                        .rev()
                        .skip_while(|ch| ch.is_whitespace())
                        .take_while(|ch| ch.is_alphanumeric())
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect();
                    let control =
                        ["if", "while", "switch", "with", "return"].contains(&keyword.as_str());
                    if !control
                        && (following.starts_with("=>") || following.starts_with(['{', ':']))
                    {
                        return true;
                    }
                    // A grouping or call parenthesis: keep walking outward so
                    // an enclosing assigned pattern is still seen.
                }
                _ => {}
            }
        }
        at = end;
    }
    false
}

/// Whether the owner's first parameter destructures `name` as itself
/// (`({ name }) =>`, `({ name = 'x' }: Opts)`), so a bare `name` operand
/// reads the first argument's `name` field. A renamed binding
/// (`{ input: name }`) or anything unreadable is not.
fn ts_destructures_field_as_itself(source: &str, name: &str) -> bool {
    let masked: Vec<char> = ts_mask_literals_and_comments(source).chars().collect();
    let Some(open) = masked.iter().position(|ch| *ch == '(') else {
        return false;
    };
    let Some(close) = ts_matching_close(&masked, open) else {
        return false;
    };
    let params: String = masked[open + 1..close].iter().collect();
    let params = params.trim_start();
    let Some(pattern_close) = params
        .starts_with('{')
        .then(|| ts_matching_close(&params.chars().collect::<Vec<_>>(), 0))
        .flatten()
    else {
        return false;
    };
    let pattern: String = params.chars().skip(1).take(pattern_close - 1).collect();
    let Some(entries) = balanced_call_arguments(&format!("{pattern})")) else {
        return false;
    };
    entries.iter().any(|entry| {
        let head = entry
            .split_once('=')
            .map_or(entry.as_str(), |(head, _)| head)
            .trim();
        head == name
    })
}

/// The operand a fallback guards: the tail of `before` after the last
/// `(`, `[`, `{`, `,`, `;`, `:`, `?` or plain assignment `=` that sits outside
/// every bracket pair closed later in `before`.
///
/// A concise arrow body is cut after `=>` only when that arrow is the
/// owner's own (`owner_arrow_head`, the owner text up to its first `=>`, ends
/// there): a nested callback's parameter can shadow an owner parameter of the
/// same name, so any other arrow keeps its head in the operand (fail closed).
fn ts_fallback_operand(
    before: &str,
    masked_before: &str,
    owner_arrow_head: Option<&str>,
) -> String {
    let masked: Vec<char> = masked_before.chars().collect();
    let mut cut = 0usize;
    let mut depth = 0usize;
    for index in (0..masked.len()).rev() {
        let ch = masked[index];
        match ch {
            ')' | ']' | '}' => {
                depth += 1;
                continue;
            }
            '(' | '[' | '{' if depth > 0 => {
                depth -= 1;
                continue;
            }
            _ if depth > 0 => continue,
            _ => {}
        }
        let assignment = ch == '='
            && masked.get(index + 1) != Some(&'=')
            && masked.get(index + 1) != Some(&'>')
            && !index
                .checked_sub(1)
                .and_then(|prev| masked.get(prev))
                .is_some_and(|prev| matches!(prev, '=' | '!' | '<' | '>'));
        let optional_chain = ch == '?' && masked.get(index + 1) == Some(&'.');
        let owner_arrow = ch == '>'
            && index.checked_sub(1).and_then(|prev| masked.get(prev)) == Some(&'=')
            && owner_arrow_head.is_some_and(|head| {
                before
                    .chars()
                    .take(index + 1)
                    .collect::<String>()
                    .trim_end()
                    .ends_with(head)
            });
        if owner_arrow
            || assignment
            || (matches!(ch, '(' | '[' | '{' | ',' | ';' | ':' | '?') && !optional_chain)
        {
            cut = index + 1;
            break;
        }
    }
    let tail: String = before.chars().skip(cut).collect();
    let tail = tail.trim();
    let tail = ["return ", "await ", "yield "]
        .iter()
        .fold(tail, |tail, keyword| {
            tail.strip_prefix(keyword).map_or(tail, str::trim_start)
        });
    tail.to_string()
}

/// The destructured-default shape: both lines share one `{ ... }` pattern
/// whose entries differ only in one entry's default value.
fn ts_destructured_default_change(
    old_line: &str,
    new_line: &str,
    owner: &TypeScriptOwner,
) -> Option<TsInputClassChange> {
    let parse = |line: &str| -> Option<(usize, usize, Vec<String>)> {
        // Brace matching on the masked line: braces inside literals or
        // comments (e.g. a `"}"` default) must not move the close.
        let masked = ts_mask_keeping_byte_offsets(line);
        let open = masked.find('{')?;
        let mut depth = 0usize;
        let mut close = None;
        for (index, ch) in masked.char_indices().skip_while(|(at, _)| *at < open) {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        close = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let close = close?;
        let entries = balanced_call_arguments(&format!("{})", line.get(open + 1..close)?))?;
        Some((open, close, entries))
    };
    let (old_open, old_close, old_entries) = parse(old_line)?;
    let (new_open, new_close, new_entries) = parse(new_line)?;
    if old_entries.len() != new_entries.len()
        || old_line[..old_open] != new_line[..new_open]
        || old_line[old_close..] != new_line[new_close..]
    {
        return None;
    }
    let mut differing = old_entries
        .iter()
        .zip(&new_entries)
        .filter(|(old, new)| old != new);
    let (old_entry, new_entry) = differing.next()?;
    if differing.next().is_some() {
        return None;
    }
    let head = |entry: &str| -> String {
        let head = entry.split_once('=').map_or(entry, |(head, _)| head);
        let head = head.split_once(':').map_or(head, |(head, _)| head);
        head.trim().trim_start_matches("...").trim().to_string()
    };
    let field = head(old_entry);
    if field.is_empty()
        || field != head(new_entry)
        || !(old_entry.contains('=') || new_entry.contains('='))
        || !field
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$'))
    {
        return None;
    }
    // The destructured source: `... } = source` (a body destructure or a
    // parenthesised assignment), else the destructured parameter itself.
    let after = old_line[old_close + 1..].trim_start();
    let source = after
        .strip_prefix('=')
        .map(str::trim_start)
        .and_then(|rest| {
            let end = rest
                .find(|ch: char| !(crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$')))
                .unwrap_or(rest.len());
            (end > 0).then(|| rest[..end].to_string())
        });
    let index = match &source {
        Some(source) => owner.params.iter().position(|param| param == source),
        None => {
            let prefix = &old_line[..old_open];
            let open_paren = prefix.rfind('(')?;
            let between = &prefix[open_paren + 1..];
            Some(between.matches(',').count())
        }
    };
    // Only a destructuring position counts: a declaration/parameter
    // pattern (`const { ... } = ...`, `{ ... } = ...`, or a parameter
    // list). An object-literal comparison elsewhere is not a default.
    let trimmed_start = old_line.trim_start();
    let destructure_context = old_line.contains("} =")
        || trimmed_start.starts_with("const ")
        || trimmed_start.starts_with("let ")
        || trimmed_start.starts_with("var ")
        || (trimmed_start.starts_with('(') && old_line.contains('{'));
    if !destructure_context {
        return None;
    }
    Some(TsInputClassChange {
        kind: TsInputClassKind::OmittedDestructuredField { field },
        target: TsInputClassTarget {
            index,
            field: None,
            position: None,
        },
        optional_trim: false,
    })
}

/// Arguments of an instance-method owner call in `observed`
/// (`receiver.method(...)`) where `receiver` is bound in the test body to
/// `new <owner class>(...)`. Method owners are called through instances,
/// not namespaces, so the namespace-receiver path cannot see them
/// (typescript_same_method_owner_identity_positive).
fn ts_instance_owner_call_arguments(
    test: &TypeScriptTest,
    observed: &str,
    owner: &TypeScriptOwner,
) -> Option<Vec<String>> {
    let class_name = owner.class_name.as_deref()?;
    let observed = observed.trim();
    for receiver in instance_call_receivers(observed, &owner.name) {
        let needle = format!("{receiver} = new {class_name}");
        let constructs = test.body_text.match_indices(&needle).any(|(at, _)| {
            super::related_tests::skip_type_arguments(&test.body_text[at + needle.len()..])
                .is_some_and(|rest| rest.trim_start().starts_with('('))
        });
        if !constructs {
            continue;
        }
        let rest = observed.strip_prefix(&receiver)?.trim_start();
        let rest = rest.strip_prefix('.')?.trim_start();
        let rest = rest.strip_prefix(owner.name.as_str())?.trim_start();
        if ts_is_one_argument_list(rest) {
            return balanced_call_arguments(&rest[1..]).map(positional_prefix);
        }
    }
    None
}

/// Whether some strong, pinned assertion of an oracle relation calls the
/// owner with an argument supplying the changed input class (#15285).
fn ts_input_class_witnessed(
    change: &TsInputClassChange,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    candidates.iter().any(|candidate| {
        let test = candidate.test;
        if !candidate.relation.uses_oracle()
            || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        {
            return false;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        let supplies_class = |assertion: &TypeScriptAssertion| {
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
                || !assertion_expected_side_is_pinned(assertion)
            {
                return false;
            }
            let Some(observed) = assertion.observed_expression.as_deref() else {
                return false;
            };
            if assertion_is_self_comparing(assertion, observed) {
                return false;
            }
            let Some(arguments) =
                ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)
                    .or_else(|| ts_instance_owner_call_arguments(test, observed, owner))
            else {
                return false;
            };
            let arguments =
                substitute_constant_arguments(arguments, test, owner, alias_map, workspace_root);
            change.supplied_by(&arguments, assertion, test)
        };
        test.assertions.iter().any(&supplies_class)
            || (matches!(change.kind, TsInputClassKind::JoinSeparator(_))
                && table_rows::join_tuple_assertions(test)
                    .iter()
                    .any(supplies_class))
    })
}

/// The detected input-class change, when no related call supplies its class.
fn ts_unwitnessed_input_class_change(
    old_line_text: Option<&str>,
    line_text: &str,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<TsInputClassChange> {
    let change = ts_input_class_change(old_line_text?, line_text, owner)?;
    (!ts_input_class_witnessed(&change, owner, candidates, alias_map, workspace_root))
        .then_some(change)
}

/// Whether the line opens a method-shaped block (`name(args) {`) that is not
/// a control-flow head.
fn nested_method_head(line: &str) -> bool {
    let trimmed = line.trim();
    let trimmed = trimmed.strip_prefix("async ").unwrap_or(trimmed);
    let trimmed = trimmed.strip_prefix('*').unwrap_or(trimmed).trim_start();
    let Some(open) = trimmed.find('(') else {
        return false;
    };
    let name = &trimmed[..open];
    if name.is_empty()
        || !name
            .chars()
            .all(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '$')
        || matches!(name, "if" | "for" | "while" | "switch" | "catch" | "with")
    {
        return false;
    }
    trimmed.trim_end().ends_with('{')
}

/// Whether the names in `observed` are the owner, a receiver of it, `Boolean`,
/// constants and object keys. A local (`Boolean(r === 6) && next(1) === 2`)
/// may hold an owner result that the written calls do not show.
fn names_only_owner_calls(observed: &str, owner_name: &str, receivers: &[String]) -> bool {
    let masked = ts_mask_literals_and_comments(observed);
    let word = |c: char| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$');
    let mut rest = masked.as_str();
    while let Some(start) = rest.find(word) {
        let before = rest[..start].trim_end();
        let tail = &rest[start..];
        let end = tail.find(|c| !word(c)).unwrap_or(tail.len());
        let name = &tail[..end];
        let key = before.ends_with(['{', ',']) && tail[end..].trim_start().starts_with(':');
        let known = matches!(name, "Boolean" | "true" | "false" | "null" | "undefined")
            || name == owner_name
            || receivers.iter().any(|receiver| receiver == name)
            || name.starts_with(|c: char| c.is_ascii_digit());
        if !known && !key {
            return false;
        }
        rest = &tail[end..];
    }
    true
}

/// Whether `observed` calls anything other than `owner_name` (an identifier
/// directly followed by `(`). The built-in `Boolean(..)` only converts a value
/// (#21991).
fn observed_has_other_call(observed: &str, owner_name: &str, builtin_boolean: bool) -> bool {
    let bytes = observed.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if (b.is_ascii_alphabetic() || !b.is_ascii()) || b == b'_' || b == b'$' {
            let start = i;
            while i < bytes.len()
                && ((bytes[i].is_ascii_alphanumeric() || !bytes[i].is_ascii())
                    || bytes[i] == b'_'
                    || bytes[i] == b'$')
            {
                i += 1;
            }
            let rest = observed[i..].trim_start();
            let name = &observed[start..i];
            let converts = builtin_boolean
                && name == "Boolean"
                && !observed[..start].trim_end().ends_with('.');
            if rest.starts_with('(') && name != owner_name && !converts {
                return true;
            }
        } else if b == b'"' || b == b'\'' || b == b'`' {
            i += 1;
            while i < bytes.len() && bytes[i] != b {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    false
}

/// Whether `observed` has a call to something other than the owner whose
/// argument list holds an owner call (#16458): `Math.max(owner(100), 100)`.
/// An owner call is a bare spelling, or a member call whose receiver is one
/// of that spelling's owner-module receivers; `Math.max` stays a wrapper
/// even when the owner is named `max`. `Promise.resolve`/`Promise.reject`
/// and the test file's identity helpers carry the value unchanged and are
/// not wrappers. String literals are skipped.
fn observed_wraps_owner_call(
    observed: &str,
    call_spellings: &[(&str, &[String])],
    identity_helpers: &[&str],
) -> bool {
    let bytes = observed.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if (b.is_ascii_alphabetic() || !b.is_ascii()) || b == b'_' || b == b'$' {
            let start = i;
            while i < bytes.len()
                && ((bytes[i].is_ascii_alphanumeric() || !bytes[i].is_ascii())
                    || bytes[i] == b'_'
                    || bytes[i] == b'$')
            {
                i += 1;
            }
            let name = &observed[start..i];
            let before = &observed[..start];
            let member = before.trim_end().ends_with('.');
            let is_owner_call = call_spellings.iter().any(|(spelling, receivers)| {
                *spelling == name
                    && (!member
                        || receivers
                            .iter()
                            .any(|receiver| *receiver == receiver_before_dot(before)))
            });
            // `Promise.resolve(owner(100))` with a `.resolves` matcher, and a
            // verified test-local identity helper (`wrap(owner(100))`), assert
            // the owner value itself: the wrapper carries it unchanged.
            let value_preserving = if member {
                matches!(name, "resolve" | "reject") && receiver_before_dot(before) == "Promise"
            } else {
                identity_helpers.contains(&name)
            };
            if is_owner_call || value_preserving {
                continue;
            }
            let Some(after_open) = observed[i..].trim_start().strip_prefix('(') else {
                continue;
            };
            let Some(close) = balanced_close_offset(after_open) else {
                continue;
            };
            let arguments = &after_open[..close];
            if call_spellings.iter().any(|(spelling, receivers)| {
                !owner_call_arguments(arguments, spelling, receivers).is_empty()
            }) {
                return true;
            }
        } else if b == b'"' || b == b'\'' || b == b'`' {
            i += 1;
            while i < bytes.len() && bytes[i] != b {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    false
}

/// The expression of a complete one-line `return <expression>;`.
pub(crate) fn returned_line_expression(line_text: &str) -> Option<&str> {
    let expression = line_text
        .trim()
        .strip_prefix("return ")?
        .trim_end()
        .strip_suffix(';')?
        .trim();
    (!expression.is_empty()).then_some(expression)
}

/// Build the named limitation message for the RIPR-SPEC-0098 downgrade arm.
///
/// Fires for SideEffect / CallDeletion families (effect sink swallowed by
/// value-shaped oracles) and for ReturnValue / FieldConstruction families
/// (strong assertions that observe an unrelated expression, not the changed
/// sink). Emits a `propagation_unknown` limitation.
pub(crate) fn ts_observation_guard_limitation(
    probe_shape: &TypeScriptProbeShape,
    line_text: &str,
    changed_field: Option<&TypeScriptChangedField>,
    candidates: &[TypeScriptRelatedCandidate<'_>],
) -> String {
    // #17566: on a one-line object literal the line-text reader names the
    // first field's value; name the single changed field's value instead.
    let changed_field_value = changed_field
        .filter(|_| matches!(probe_shape.family, ProbeFamily::FieldConstruction))
        .map(|field| field.value.clone());
    let sink_hint = changed_field_value
        .or_else(|| {
            typescript_missing_discriminator_value(&probe_shape.family, line_text)
                .map(|disc| strip_synthesized_prefix(&disc).to_string())
        })
        .map(|raw| format!(" (`{raw}`)"))
        .unwrap_or_default();
    if matches!(
        probe_shape.family,
        ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction
    ) {
        return format!(
            "propagation_unknown: changed value sinks to the owner return value or constructed object{sink_hint}; \
             all strong assertions observe an unrelated expression, not the changed sink; \
             propagation unknown"
        );
    }
    if candidates
        .iter()
        .filter(|c| c.relation.uses_oracle())
        .any(|c| {
            c.test
                .assertions
                .iter()
                .any(|a| oracle::compares_fixed_literals(a, &c.test.file))
        })
    {
        return format!(
            "propagation_unknown: comparing two fixed literals cannot observe the changed call effect{sink_hint}. No other assertion establishes that observation."
        );
    }
    // Describe the non-escaping sink where possible.
    format!(
        "propagation_unknown: changed value sinks to a non-escaping call effect{sink_hint}; \
         all strong assertions observe the owner return value, not this call effect; \
         propagation unknown"
    )
}

// ── Predicate boundary witness (RIPR-SPEC-0027) ──────────────────────────────

/// The finding-wide inputs every row's boundary activation reads (#5527).
#[derive(Clone, Copy)]
pub(crate) struct TsBoundaryRowContext<'a> {
    pub(crate) boundary: &'a TsPredicateBoundary,
    /// The module-derived boundary fact, when loaded; only a row that does
    /// not witness reads it.
    pub(crate) boundary_fact: Option<&'a TypeScriptBoundaryFact>,
    pub(crate) line_text: &'a str,
    /// Full changed source line for branch/source provenance checks.
    pub(crate) source_line: &'a str,
    pub(crate) owner: &'a TypeScriptOwner,
    /// Every parsed test, so a row can blank its file's other test bodies.
    pub(crate) sibling_tests: &'a [TypeScriptTest],
    pub(crate) alias_map: Option<&'a TsAliasMap>,
    pub(crate) workspace_root: Option<&'a Path>,
    /// RIPR-SPEC-0249 rule 1 class pins that read strong for this change.
    pub(crate) pin_facts: Option<&'a PinFacts>,
    /// The whole edit negates one equality operator of the changed
    /// comparison (#12281): every input that reaches it takes the other
    /// branch, so a `typeof` guard is flipped by an input of any kind.
    pub(crate) equality_negation: bool,
    /// The bounded re-export index, so a barrel or renamed re-export local
    /// (`import { discount as d } from '../src'`) witnesses as the owner's
    /// relation reads it (#16470). `None` reads no re-export spelling.
    pub(crate) reexport_index: Option<&'a ReExportIndex>,
    /// #18978: the literals a call input must carry to witness a
    /// constant-only comparison edit, in place of the comparison's own
    /// literal (at which the old and new code agree). `None` reads the
    /// comparison's literals.
    pub(crate) witness_literals: Option<&'a [String]>,
    /// #22276: whether the owner returns another value on the old line than on
    /// the new one for these arguments, for an edit of only the comparison's
    /// operator that agrees at the compared value. It replaces every other
    /// reading of the arguments.
    pub(crate) operator_differs: Option<TsCallDiffers<'a>>,
    /// #22299: whether the changed code alone returns the expected value for
    /// these arguments, for any other one-line edit of a comparison. It only
    /// adds to the readings of the arguments: a side of the comparison can be
    /// computed (`value + 1 <= min`), and then no argument spells the boundary.
    pub(crate) only_new_returns: Option<TsExpectedRun<'a>>,
    /// #22431: a single replaced line allows both versions to be read.
    /// Withdraw credit when the assertion cannot distinguish them.
    pub(crate) returns_expected: Option<TsReturnsExpected<'a>>,
    /// #20481: the edit only makes the equality strict or loose. The call then
    /// witnesses it by one of the few inputs the two versions answer
    /// differently, at a call that reaches the comparison and lets it decide.
    pub(crate) strictness: Option<&'a super::strictness_edit::StrictnessEdit>,
    /// The changed line in the owner file (`owner.start_line` is line 1).
    pub(crate) changed_line: usize,
}

/// #22276: whether every tested call returns another value on the old line than
/// on the new one once its `subject` argument is `input`: the call a repair would
/// ask for. `None` when the calls disagree, or one of them is not read.
fn differs_beside_tested_calls(
    subject: &str,
    input: i64,
    OwnerImportScope {
        owner,
        alias_map,
        workspace_root,
    }: OwnerImportScope<'_>,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    differs: TsCallDiffers<'_>,
) -> Option<bool> {
    let position = owner.params.iter().position(|name| name == subject)?;
    let mut calls: Vec<Vec<String>> = if owner.params.len() == 1 {
        vec![vec![input.to_string()]]
    } else {
        candidates
            .iter()
            .filter(|candidate| candidate.relation.uses_oracle())
            .flat_map(|candidate| {
                let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
                let receivers = unshadowed_owner_namespace_receivers(
                    candidate.test,
                    owner,
                    alias_map,
                    workspace_root,
                );
                candidate
                    .test
                    .assertions
                    .iter()
                    .filter_map(|assertion| assertion.observed_expression.as_deref())
                    .flat_map(|observed| {
                        names.iter().flat_map(|name| {
                            // A namespace holds the owner under its own name.
                            let receivers = receivers.as_slice();
                            let receivers = match *name == owner.name {
                                true => receivers,
                                false => &[],
                            };
                            owner_call_arguments(observed, name, receivers)
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    for call in &mut calls {
        *call.get_mut(position)? = input.to_string();
    }
    calls.sort();
    calls.dedup();
    let mut answers = calls.iter().map(|call| differs(call));
    let first = answers.next()??;
    answers.all(|answer| answer == Some(first)).then_some(first)
}

/// Runs both versions of the owner on the arguments of one written call.
pub(crate) type TsCallDiffers<'a> = &'a dyn Fn(&[String]) -> Option<bool>;

/// Runs both versions of the owner on the arguments of one written call and
/// compares each result with the expected value.
pub(crate) type TsExpectedRun<'a> = &'a dyn Fn(&[String], &str) -> Option<ReturnsExpected>;

impl ReturnsExpected {
    fn observed(self, result: CallResult, settles_subject: bool) -> PrimitiveMatch {
        match result {
            CallResult::Direct if settles_subject => {
                self.resolved.unwrap_or(PrimitiveMatch::Neither)
            }
            CallResult::Direct => self.raw,
            _ => self.awaited,
        }
    }
}

/// The predicate and text-return readers share the same bounded runs.
/// Keep the first refusal for advice only if no assertion witnesses the edit.
#[derive(Clone, Copy)]
pub(crate) struct TsReturnsExpected<'a> {
    run: TsExpectedRun<'a>,
    refusal: &'a std::cell::Cell<Option<&'static str>>,
    require_different_returns: bool,
}

impl TsReturnsExpected<'_> {
    fn record_refusal(self, reason: &'static str) {
        if self.refusal.get().is_none() {
            self.refusal.set(Some(reason));
        }
    }

    pub(super) fn rejects(
        self,
        arguments: &[String],
        expected: &str,
        settles_subject: bool,
        result: CallResult,
    ) -> bool {
        let Some(answer) = (self.run)(arguments, expected) else {
            return false;
        };
        // Check the final subject first. An inner await consumes a thenable
        // before a promise matcher runs, while an outer wrapper restores one.
        let observed = answer.observed(result, settles_subject);
        let reason = match result {
            CallResult::Awaited | CallResult::AwaitedWrapper(_) if settles_subject => {
                "An assertion expects a promise after the test has already awaited its result."
            }
            CallResult::Wrapped(_) if !settles_subject => {
                "An assertion compares a promise directly with a literal. It needs to check the settled value."
            }
            CallResult::Wrapped("reject") | CallResult::AwaitedWrapper("reject") => {
                "The test waits for a fulfilled value from a promise it explicitly rejects."
            }
            CallResult::Direct if settles_subject && answer.resolved.is_none() => {
                "An assertion expects a promise, but the tested call returns a plain value on both versions."
            }
            _ if observed == PrimitiveMatch::Neither
                && answer.resolved.is_some()
                && (settles_subject || result != CallResult::Direct) =>
            {
                "Neither version gives the assertion its expected value after settlement."
            }
            _ if observed == PrimitiveMatch::Neither => {
                "An assertion expects a value that neither version returns for the tested input."
            }
            _ if self.require_different_returns && observed == PrimitiveMatch::Both => {
                "The tested call returns the expected value both before and after the change."
            }
            _ => return false,
        };
        self.record_refusal(reason);
        true
    }
}

/// How many different asserted calls of one finding are run (#22299). Each run
/// reads the owner's file twice, and a file of generated rows holds thousands.
const MAX_CALLS_RUN: usize = 200;

/// One related test's activation of the changed predicate boundary (#5527).
/// `Witnessed` when static evidence shows that a strong, family-matching
/// assertion of THIS test observes an owner call that sits at the changed
/// predicate's boundary; the finding-wide witness is
/// [`ts_predicate_boundary_witnessed_by_rows`] over every row. Non-predicate
/// families are not gated (`NotApplicable`). A row that does not witness is
/// split by its input side in [`row_boundary_input_activation`].
///
/// A strong exact assertion somewhere in a related test does not show that the
/// changed comparison is discriminated: `shippingFee(60)` and `shippingFee(10)`
/// both behave identically under `total > 50` and `total >= 50`. Only an input
/// at the boundary (`total == 50`) tells the two apart, so `Exposed` requires
/// an assertion whose observed owner call carries that boundary:
///
/// - **One literal operand** (`total >= 50`, `status === 'paid'`): an argument
///   of the observed owner call carries the literal at a position the
///   comparison reads, standing alone as a value (#4102 guards 1 and 2) —
///   either the whole argument is the literal, or an object-literal argument
///   pins the comparison operand's field to it (`{ total: 50 }`). A literal
///   inside a larger expression (`price + 100`) leaves the effective input
///   unknown and never witnesses. With owner parameter facts, an argument at
///   or beyond the declared arity is dead (`applyDiscount(150, 100)` against
///   a single-parameter owner never reads `100`), and when the compared
///   operand names an owner parameter the literal must sit in exactly that
///   parameter's position; without parameter facts (destructured or rest
///   signatures) the position check degrades to arity-blind matching rather
///   than guessing.
/// - **Expected side liveness** (#4102 guard 5): a dynamically resolved
///   expectation (`toBe(applyDiscount(100))`) and a self-comparing tautology
///   cannot discriminate. When the owner body is available, a dead expected
///   literal — one that matches neither the changed behavior's value at the
///   boundary input nor, when checkable, differs from the unchanged
///   behavior's — cannot witness either; unresolved checks leave the witness
///   decision unchanged rather than fabricate runtime facts.
/// - **No literal operand** (`count <= limit`): the adapter has no literal to
///   map, so it accepts the same textual witness the Rust boundary evidence
///   accepts without value resolution — two identical LIVE arguments in one
///   observed owner call (`isAllowed(5, 5)`) — or an object-literal argument
///   that names both operands with identical values (`PriceLabel({ amount:
///   100, threshold: 100 })`). Otherwise the boundary is not witnessed.
/// - **No parseable comparison** (`if (Number.isNaN(n))`, `case 'gold':`) or an
///   ambiguous fallback shape (`}`): nothing statically ties a test to the
///   changed branch, so this fails closed.
///
/// Observation keys on `observed_expression` (the `expect(<expr>)` argument).
/// When it is absent, or names a local such as `result`, the witness fails
/// closed; the finding then takes the existing weak path.
///
/// Identity and liveness guards (#4102): a receiver-qualified call
/// (`pricing.applyDiscount(100)`) witnesses only when the receiver binds to
/// the owner's own module (a namespace import of the owner file; the landed
/// receiver resolution keeps a same-named method on an unrelated receiver —
/// `other.total(50)`, including a test-local object — from witnessing); a
/// test body that declares its own same-name function or const calls the
/// shadow, not the owner, so a shadowing candidate cannot witness at all; an
/// expected side that itself calls the owner is a tautology; and a dead
/// expected literal cannot witness. Every unresolved case leaves the
/// decision on the existing path rather than guessing.
///
/// Residual over-credit (#4102, disclosed): when the compared operand is a
/// derived local (`const total = raw * 2;`) the adapter cannot map it to a
/// parameter, so any position the known arity reads is accepted. That stays
/// advisory.
fn predicate_operands_kept_above_change(
    strictness: Option<&super::strictness_edit::StrictnessEdit>,
    owner: &TypeScriptOwner,
    changed_line: usize,
    left: &str,
    right: &str,
) -> bool {
    strictness.is_some()
        || owner.source_text.as_deref().is_none_or(|source| {
            super::clause_witness::operands_kept_above_line(
                source,
                changed_line.saturating_sub(owner.source_start_line()),
                left,
                right,
                &owner.params,
            )
        })
}

pub(crate) fn ts_predicate_boundary_row_activation(
    context: &TsBoundaryRowContext<'_>,
    candidate: &TypeScriptRelatedCandidate<'_>,
) -> TypeScriptPredicateActivation {
    let TsBoundaryRowContext {
        boundary,
        boundary_fact,
        line_text,
        source_line,
        owner,
        sibling_tests,
        alias_map,
        workspace_root,
        pin_facts,
        equality_negation,
        reexport_index,
        witness_literals,
        operator_differs,
        only_new_returns,
        returns_expected,
        strictness,
        changed_line: _,
    } = *context;
    let (left, right, nullish_boundary) = match boundary {
        TsPredicateBoundary::NotPredicate => return TypeScriptPredicateActivation::NotApplicable,
        // #22299: running both versions needs no named boundary.
        TsPredicateBoundary::Unparsed if only_new_returns.is_some() => ("", "", false),
        TsPredicateBoundary::Unparsed => return TypeScriptPredicateActivation::Unresolved,
        TsPredicateBoundary::Parsed {
            left,
            right,
            nullish,
        } => (left.as_str(), right.as_str(), *nullish),
    };
    let operands_kept =
        predicate_operands_kept_above_change(strictness, owner, context.changed_line, left, right);
    let unparsed = matches!(boundary, TsPredicateBoundary::Unparsed);
    if !candidate.relation.uses_oracle() {
        return TypeScriptPredicateActivation::Unresolved;
    }
    // Shadow guard (#4102): a test body that declares its own
    // `function <owner>(...)` / `const <owner> = ...` executes the local
    // declaration, not the changed owner — its assertions cannot witness
    // the owner's boundary however boundary-shaped they look.
    if local_identifier_declared_in_test_body(&candidate.test.body_text, &owner.name) {
        return TypeScriptPredicateActivation::Unresolved;
    }
    let owner_receivers =
        unshadowed_owner_namespace_receivers(candidate.test, owner, alias_map, workspace_root);
    // A renamed import of the owner is called bare (`d(100)`); a member
    // call `x.d(...)` never names it, so aliases take no receivers. The
    // aliases are the ones that give a test its `ImportAliasOwnerCall`
    // relation: one binding-identity rule, so a body-local, destructured or
    // enclosing-scope shadow of the alias never witnesses (#16452).
    let mut alias_locals =
        import_alias_owner_locals(candidate.test, owner, alias_map, workspace_root);
    // #16470: a local that reaches the owner through a barrel or a renamed
    // re-export is the same binding the `ReExportChainFollowed` relation
    // credits, with the same shadow guards.
    if let Some(index) = reexport_index {
        for local in
            reexport_owner_call_locals(candidate.test, owner, index, alias_map, workspace_root)
        {
            if local != owner.name && !alias_locals.contains(&local) {
                alias_locals.push(local);
            }
        }
    }
    let default_member_calls =
        renamed_default_member_calls(candidate.test, owner, alias_map, workspace_root);
    alias_locals.extend(default_member_calls.iter().map(String::as_str));
    // #16482: a method is called through a receiver the relation resolved:
    // a local bound to `new C()`, the class itself for a static, or an inline
    // `new C(...)`, which the assertion loop rewrites to one placeholder
    // receiver. The receiver rule is the relation's own, so a rebound,
    // replaced, spied or mocked method names no receiver here.
    let method_receivers = super::related_tests::method_call_receivers(
        candidate.test,
        owner,
        alias_map,
        workspace_root,
    );
    let mut witness_receivers = owner_receivers.clone();
    let mut inline_new_constructors: &[String] = &[];
    if let Some(receivers) = method_receivers.as_ref() {
        for receiver in &receivers.bound {
            if !witness_receivers.contains(receiver) {
                witness_receivers.push(receiver.clone());
            }
        }
        if !receivers.constructors.is_empty() {
            inline_new_constructors = &receivers.constructors;
            witness_receivers.push(INLINE_NEW_RECEIVER.to_string());
        }
    }
    let no_receivers: &[String] = &[];
    let call_spellings: Vec<(&str, &[String])> =
        std::iter::once((owner.name.as_str(), witness_receivers.as_slice()))
            .chain(alias_locals.iter().map(|alias| (*alias, no_receivers)))
            .collect();
    let identity_helpers: Vec<&str> = candidate
        .test
        .identity_helpers_in_file
        .iter()
        .map(String::as_str)
        .collect();
    // #4104-E3: a constant-shaped boundary operand reads its value from
    // the owner's own module declaration. Resolution is per candidate so
    // the test's scope never substitutes a value the owner cannot see;
    // an unresolved or ambiguous constant keeps the operand text, which
    // simply leaves the no-literal path below in charge.
    let (effective_left, effective_right) =
        resolve_owner_module_boundary_constants(left, right, owner, workspace_root);
    let literals: Vec<&str> = match witness_literals {
        Some(witness) => witness.iter().map(String::as_str).collect(),
        None => [effective_left.as_str(), effective_right.as_str()]
            .into_iter()
            .filter(|operand| is_boundary_literal(operand))
            .collect(),
    };

    // The boundary input reached an observed owner call, but an
    // expected-side guard refused the assertion: present, not discriminated.
    let mut reached = false;
    // #22299: an assertion that another statement can skip shows nothing.
    let runs_straight = only_new_returns.is_some()
        && super::returned_value_witness::runs_straight_through(&ts_mask_literals_and_comments(
            &candidate.test.body_text,
        ));
    let loop_exits = std::cell::OnceCell::new();
    for assertion in &candidate.test.assertions {
        let pins_class =
            pin_facts.is_some_and(|facts| facts.credits(&candidate.test.file, assertion));
        if !pins_class
            && (assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
                || !ts_oracle_kind_matches_seam(&assertion.oracle_kind, &ProbeFamily::Predicate))
        {
            continue;
        }
        let Some(written_observed) = assertion.observed_expression.as_deref() else {
            continue;
        };
        // Expected-side guard (#4102): a dynamically resolved expected
        // side cannot tie the assertion to a concrete boundary outcome.
        if !assertion_expected_side_is_pinned(assertion) {
            continue;
        }
        // Expected-side guard (#4102): a self-comparing expectation
        // (`toBe(applyDiscount(100))`) is a tautology that discriminates
        // nothing.
        if assertion_is_self_comparing(assertion, written_observed) {
            continue;
        }
        // The placeholder receiver stands only for a rewritten `new C(...)`:
        // a test that spells the placeholder itself names some other object.
        if !inline_new_constructors.is_empty() && written_observed.contains(INLINE_NEW_RECEIVER) {
            continue;
        }
        // #16496: a call spelled only inside a comment supplies no arguments.
        let uncommented = observed_without_comments(written_observed);
        let observed_text = rewrite_inline_new_receivers(&uncommented, inline_new_constructors);
        let observed = observed_text.as_ref();
        // #16496: the whole owner call the asserted value is, once modeled
        // value-preserving layers (parentheses, `await`, `Promise.resolve`, an
        // identity helper, a throw thunk, a type-only suffix) are removed. The
        // outer-call selections below read that call, so a parenthesized
        // `(owner(90, owner(100)))` keeps only the outer arguments.
        let whole_call = whole_owner_call(observed, &call_spellings, &identity_helpers);
        // #22229: `owner(undefined).kind` observes a value changed in `kind` as
        // the whole call does. A sibling property is no such read.
        let read_through = strictness
            .filter(|_| whole_call.is_none())
            .and_then(|edit| edit.read_through(observed));
        let whole_call = whole_call
            .or_else(|| whole_owner_call(read_through?, &call_spellings, &identity_helpers));
        let read_local = read_through.map(|object| TypeScriptAssertion {
            observed_expression: Some(object.to_string()),
            ..assertion.clone()
        });
        let mut result = whole_call.map_or(CallResult::Direct, |call| call.result);
        let observed = whole_call.map_or(observed, |call| call.text);
        let mut argument_lists = owner_call_arguments(observed, &owner.name, &owner_receivers);
        // #16458: when the asserted value is one whole owner call, only its
        // own arguments count. A nested `owner(90, owner(100))` asserts the
        // outer result, which the inner call's boundary input need not move.
        if observed_is_one_owner_call_spelling(observed, &owner.name, &owner_receivers) {
            argument_lists.truncate(1);
        }
        // #16482: a method receiver witnesses only when the asserted value is
        // the whole method call (`expect(cart.discount(100))`), as a renamed
        // import does below. A comparison (`cart.discount(100) > 0`), an
        // arithmetic wrapper or a call spelled only in a comment can map both
        // sides of the boundary to one passing value. Only the outer call's
        // arguments count.
        if witness_receivers.len() > owner_receivers.len()
            && observed_is_one_owner_call_spelling(observed, &owner.name, &witness_receivers)
            && let Some(outer_method_arguments) =
                owner_call_arguments(observed, &owner.name, &witness_receivers)
                    .into_iter()
                    .next()
        {
            argument_lists = vec![outer_method_arguments];
        }
        // A renamed import witnesses only when the asserted value is the
        // whole alias call (`expect(d(100))`): a wrapper such as
        // `Math.max(d(100), 100)` may map both sides of the boundary to one
        // value, and nothing here models its effect (#16452). Only the
        // outer call's arguments count: matches come in source order, so the
        // whole-call check makes the first one the outer call, and a nested
        // `d(90, d(100))` must not witness through its inner call.
        //
        // When the whole asserted value is one alias call, the owner-name
        // calls found above sit inside its arguments (`d(90, discount(100))`),
        // so they are dropped: the outer call alone is asserted.
        if let Some(outer_alias_arguments) = alias_locals
            .iter()
            .filter(|alias| observed_is_one_owner_call_spelling(observed, alias, no_receivers))
            .find_map(|alias| {
                owner_call_arguments(observed, alias, no_receivers)
                    .into_iter()
                    .next()
            })
        {
            argument_lists = vec![outer_alias_arguments];
        }
        // The arguments above come from the asserted text itself; the one-hop
        // local below reads them from its initializer instead.
        let arguments_from_asserted_text = !argument_lists.is_empty();
        // #4104-E1: the canonical `const result = owner(...);
        // expect(result).toBe(...)` idiom observes the owner call through
        // a one-hop local binding. When the bare local carries no owner
        // reference, its single immutable initializer IS the observed
        // call, and its arguments flow through the same witness path.
        if argument_lists.is_empty()
            && let Some((initializer_arguments, local_result)) =
                call_spellings.iter().find_map(|(name, receivers)| {
                    ts_observed_local_owner_call_arguments(
                        candidate.test,
                        read_local.as_ref().unwrap_or(assertion),
                        name,
                        receivers,
                    )
                })
        {
            argument_lists.push(initializer_arguments);
            result = local_result;
        }
        let strict_numeric_kind = comparison_requires_strict_numeric_kind(line_text);
        for arguments in argument_lists {
            // #4104-E3: an argument that names a boundary constant in the
            // test's own scope is the resolved constant value by entity
            // identity; everything downstream (position, arity,
            // standalone-literal, object pin) reads the substitution.
            let arguments = substitute_constant_arguments(
                arguments,
                candidate.test,
                owner,
                alias_map,
                workspace_root,
            );
            // #20342: `const longest = '1'.repeat(100); parse(longest)` reaches
            // a length boundary as the string itself does.
            let arguments = if left.ends_with(".length") || right.ends_with(".length") {
                substitute_string_arguments(arguments, candidate.test)
            } else {
                arguments
            };
            let witnessed = if unparsed {
                false
            } else if let Some(strictness) = strictness {
                strictness.input_decides(owner, &arguments, &candidate.test.file)
            } else if let Some(differs) = operator_differs {
                // #22276: no value of the comparison tells the versions apart,
                // so both run on this call's own arguments.
                differs(&arguments) == Some(true)
            } else if let Some(operand) = left.strip_prefix("typeof ") {
                // #11196: a `typeof <param> == "<kind>"` guard is witnessed by
                // an input of that kind, never by the kind's name as a string.
                // #12281: when the edit only negates the guard's operator, an
                // input of any statically written kind takes the other branch.
                typeof_kind_input_reaches_read_argument(
                    &arguments,
                    operand,
                    right,
                    owner,
                    equality_negation,
                )
            } else if nullish_boundary {
                // #4104-E2 repair (review thread PRRT_kwDOSiSx0c6mUkkI):
                // for a nullish-coalescing boundary only the NULLISH
                // input — `null` / `undefined` at the LEFT operand's read
                // position — can flip the changed fallback. A non-nullish
                // call (`pickLabel("temp")`) never evaluates the right
                // fallback, so the fallback literal is never creditable
                // through the comparison-literal path, and the
                // identical-arguments coincidence cannot evaluate it
                // either. A literal left operand makes the coalesce
                // constant: no runtime input is ever nullish there.
                !is_boundary_literal(&effective_left)
                    && nullish_argument_reaches_read_argument(&arguments, &effective_left, owner)
            } else if literals.is_empty() {
                call_has_identical_arguments(
                    &arguments,
                    &owner.params,
                    &effective_left,
                    &effective_right,
                ) || object_argument_pins_operands_equal(
                    &arguments,
                    &effective_left,
                    &effective_right,
                    &owner.params,
                )
            } else {
                // #21365: a loop above the comparison may end the call first.
                let runs_past_loops = || {
                    let expected = matches!(
                        assertion.oracle_kind,
                        OracleKind::ExactValue | OracleKind::WholeObjectEquality
                    )
                    .then_some(assertion.expected_value_or_variant.as_deref())
                    .flatten();
                    !loop_exits
                        .get_or_init(|| ts_loop_exits_before(owner, source_line))
                        .may_give(expected)
                };
                literals.iter().any(|literal| {
                    boundary_literal_reaches_read_argument(
                        &arguments,
                        literal,
                        &effective_left,
                        &effective_right,
                        owner,
                        strict_numeric_kind,
                        &runs_past_loops,
                    )
                })
            };
            // #22299: the assertion must hold on the changed code and fail on
            // the old. An operator edit has its own answer above.
            let read_by_running = !witnessed
                && operator_differs.is_none()
                && strictness.is_none()
                && runs_straight
                && assertion.error_payload.is_none()
                && only_new_returns
                    .zip(assertion.expected_value_or_variant.as_deref())
                    .and_then(|(returns, expected)| returns(&arguments, expected))
                    .is_some_and(|answer| {
                        if answer.raw != PrimitiveMatch::OnlyNew {
                            return false;
                        }
                        if answer.resolved.is_none()
                            || answer.observed(result, assertion.settles_subject)
                                == PrimitiveMatch::OnlyNew
                        {
                            return true;
                        }
                        // The raw difference cannot witness the awaited check.
                        // Keep any separate direct witness as the cited test.
                        if let Some(checks) = returns_expected {
                            checks.record_refusal(
                                "The awaited result does not show that only the changed version matches.",
                            );
                        }
                        false
                    });
            if !witnessed && !read_by_running {
                continue;
            }
            // #22228: a write through parentheses, a cast or `!` above the
            // comparison may change what the parameter reads.
            if !operands_kept {
                reached = true;
                continue;
            }
            // #19510: another clause may keep the changed one from deciding.
            // A strictness edit has read the other clauses already (#20481), and so
            // has running both versions (#22276, #22299).
            if strictness.is_none()
                && operator_differs.is_none()
                && !read_by_running
                && !super::clause_witness::other_clauses_permit(
                    source_line,
                    left,
                    right,
                    &arguments,
                    &owner.params,
                    owner.source_text.as_deref(),
                )
            {
                continue;
            }
            // #16458: a wrapper call around the owner (`Math.max(owner(100),
            // 100)`) may map both sides of the boundary to one value, and
            // nothing here models its effect: the boundary input reached the
            // owner, but this assertion does not discriminate it. A helper
            // inside the owner's own arguments (`owner(100, getTier())`) is
            // not a wrapper: the asserted value is still the owner result.
            if observed_wraps_owner_call(observed, &call_spellings, &identity_helpers) {
                reached = true;
                continue;
            }
            // #16496: the asserted value must be the whole owner call, or a
            // modeled value-preserving form of it. A comparison
            // (`discount(100) > 0`), arithmetic or a ternary around the call
            // can map both sides of the boundary to one passing value: the
            // input reached the owner, but this assertion does not
            // discriminate it. Renamed imports and method receivers follow the
            // same rule above.
            if arguments_from_asserted_text && whole_call.is_none() {
                reached = true;
                continue;
            }
            // Expected-side guards (#4102): a self-comparing expectation
            // (`toBe(applyDiscount(100))`) never discriminates, and a dead
            // expected literal (`toBe(999)` when the changed behavior
            // produces `90` at the boundary input) proves nothing — the
            // changed value never reaches a passing assertion.
            if call_spellings
                .iter()
                .any(|(name, _)| expected_side_calls_owner(assertion, name))
            {
                reached = true;
                continue;
            }
            if let Some(expected) = assertion.expected_value_or_variant.as_deref()
                && !read_by_running
                && !left.starts_with("typeof ")
                && expected_side_is_live_at_source(
                    owner,
                    source_line,
                    line_text,
                    &effective_left,
                    &effective_right,
                    &arguments,
                    expected,
                ) == Some(false)
            {
                reached = true;
                continue;
            }
            // #22299, #22431: spelling a boundary argument does not make
            // an exact check distinguish the two versions. Preserve the
            // existing advice for numeric expectations ruled out above.
            let wrapper = match result {
                CallResult::Wrapped(method) | CallResult::AwaitedWrapper(method) => Some(method),
                _ => None,
            };
            if (operator_differs.is_some()
                || read_by_running
                || (assertion.oracle_kind == OracleKind::ExactValue
                    && super::returned_value_witness::strict_primitive_equality(assertion)))
                && assertion.error_payload.is_none()
                && let Some(expected) = assertion.expected_value_or_variant.as_deref()
                && let Some(checks) = returns_expected
                && !wrapper.is_some_and(|method| {
                    super::related_tests::test_binds_promise(candidate.test, method)
                        // A rejection matcher can observe the reason. Its
                        // binding may be implicit and leave the kind exact.
                        || (method == "reject" && assertion.settles_subject
                            && ts_mask_literals_and_comments(&candidate.test.body_text).contains("rejects"))
                })
                && checks.rejects(&arguments, expected, assertion.settles_subject, result)
            {
                reached = true;
                continue;
            }
            return TypeScriptPredicateActivation::Witnessed;
        }
    }
    if unparsed {
        return TypeScriptPredicateActivation::Unresolved;
    }
    if reached {
        return TypeScriptPredicateActivation::ReachedWithoutDiscriminator;
    }
    row_boundary_input_activation(
        boundary_fact,
        owner,
        candidate,
        sibling_tests,
        &owner_receivers,
        alias_map,
        workspace_root,
        owner_module_names_owner_once,
    )
}

/// A zero or empty expected value is treated as matching a field's initial
/// state, so pinning it cannot show an update ran: a scalar
/// zero/empty/false/null/undefined, or an array or object holding only such
/// values at every depth (`[]`, `[0, 0]`, `[[], '']`, `{}`, `{ _: [], n: 0 }`).
/// Conservative by design: a container of zero-like values may under-credit a
/// real pin, never over-credit one.
pub(crate) fn ts_expected_is_zero_like(expected: &str) -> bool {
    let compact: String = expected.split_whitespace().collect();
    if matches!(
        compact.as_str(),
        "0" | "\"\"" | "''" | "``" | "false" | "null" | "undefined"
    ) {
        return true;
    }
    (compact.starts_with('{') || compact.starts_with('[')) && zero_like_container(expected)
}

/// Whether every leaf of an all-literal array or object text is zero-like.
/// Reads the literal grammar (`[..]`, `{ key: value }`, quoted strings, bare
/// scalars) with a tiny scanner; anything it cannot read is not zero-like.
fn zero_like_container(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut at = 0;
    let ok = zero_like_value(&chars, &mut at);
    skip_ws(&chars, &mut at);
    ok && at == chars.len()
}

fn skip_ws(chars: &[char], at: &mut usize) {
    while chars.get(*at).is_some_and(|ch| ch.is_whitespace()) {
        *at += 1;
    }
}

fn zero_like_value(chars: &[char], at: &mut usize) -> bool {
    skip_ws(chars, at);
    match chars.get(*at) {
        Some('[') => {
            *at += 1;
            loop {
                skip_ws(chars, at);
                match chars.get(*at) {
                    Some(']') => {
                        *at += 1;
                        return true;
                    }
                    Some(',') => *at += 1,
                    Some(_) => {
                        if !zero_like_value(chars, at) {
                            return false;
                        }
                    }
                    None => return false,
                }
            }
        }
        Some('{') => {
            *at += 1;
            loop {
                skip_ws(chars, at);
                match chars.get(*at) {
                    Some('}') => {
                        *at += 1;
                        return true;
                    }
                    Some(',') => *at += 1,
                    Some(_) => {
                        // The key carries no value; skip it up to its colon.
                        if matches!(chars.get(*at), Some('"' | '\'')) {
                            if scan_quoted(chars, at).is_none() {
                                return false;
                            }
                        } else {
                            while chars.get(*at).is_some_and(|ch| *ch != ':') {
                                *at += 1;
                            }
                        }
                        skip_ws(chars, at);
                        if chars.get(*at) != Some(&':') {
                            return false;
                        }
                        *at += 1;
                        if !zero_like_value(chars, at) {
                            return false;
                        }
                    }
                    None => return false,
                }
            }
        }
        Some('"' | '\'' | '`') => scan_quoted(chars, at).is_some_and(|inner| inner.is_empty()),
        Some(_) => {
            let start = *at;
            while chars
                .get(*at)
                .is_some_and(|ch| !matches!(ch, ',' | ']' | '}') && !ch.is_whitespace())
            {
                *at += 1;
            }
            let token: String = chars[start..*at].iter().collect();
            matches!(token.as_str(), "0" | "false" | "null" | "undefined")
        }
        None => false,
    }
}

/// Consume a quoted string at `at` and return its inner text.
fn scan_quoted(chars: &[char], at: &mut usize) -> Option<String> {
    let quote = *chars.get(*at)?;
    *at += 1;
    let mut inner = String::new();
    while let Some(&ch) = chars.get(*at) {
        *at += 1;
        if ch == '\\' {
            inner.push(ch);
            inner.push(*chars.get(*at)?);
            *at += 1;
        } else if ch == quote {
            return Some(inner);
        } else {
            inner.push(ch);
        }
    }
    None
}

/// RIPR-SPEC-0243 decision 18: whether some strong, pinned, exact-value assertion
/// of an oracle relation reads the updated field from an instance the test
/// called the owner method on.
pub(crate) fn ts_field_update_witnessed(
    change: &FieldUpdateChange,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
) -> bool {
    candidates.iter().any(|candidate| {
        let test = candidate.test;
        if !candidate.relation.uses_oracle()
            || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        {
            return false;
        }
        let masked = ts_mask_literals_and_comments(&test.body_text);
        test.assertions.iter().any(|assertion| {
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
                || !matches!(assertion.oracle_kind, OracleKind::ExactValue)
            {
                return false;
            }
            let pinned = assertion_expected_side_is_pinned(assertion);
            let Some(observed) = assertion.observed_expression.as_deref() else {
                return false;
            };
            if assertion_is_self_comparing(assertion, observed) {
                return false;
            }
            // The read inside this assertion's own line of the test body.
            let Some(relative) = assertion.line.checked_sub(test.line) else {
                return false;
            };
            let line_start: usize = masked
                .split_inclusive('\n')
                .take(relative)
                .map(str::len)
                .sum();
            let line_end = masked[line_start..]
                .find('\n')
                .map_or(masked.len(), |at| line_start + at);
            let observed = observed.trim();
            // A pinned zero or empty value matches the field's initial state, so the
            // update could be deleted without failing the assertion.
            if assertion
                .expected_value_or_variant
                .as_deref()
                .is_some_and(ts_expected_is_zero_like)
            {
                return false;
            }
            masked[line_start..line_end]
                .match_indices(observed)
                .any(|(at, _)| {
                    // The assertion observes the field itself, not a derived
                    // value (`stats.hits - stats.hits`).
                    let read = line_start + at;
                    if pinned {
                        return ts_field_update_precedes_read(change, &owner.name, &masked, read)
                            .is_some_and(|receiver| {
                                observed == format!("{receiver}.{}", change.field)
                            });
                    }
                    // A table-driven expected side: the witness proves the loops
                    // around the call run at least once for a nonzero row.
                    ts_field_update_precedes_read_through_loops(change, &owner.name, &masked, read)
                        .is_some_and(|receiver| {
                            observed == format!("{receiver}.{}", change.field)
                                && ts_expected_identifier(&masked[read + observed.len()..line_end])
                                    .is_some_and(|expected| {
                                        ts_table_expected_witnessed(
                                            &owner.name,
                                            &receiver,
                                            &masked,
                                            expected,
                                            read,
                                        )
                                    })
                        })
                })
        })
    })
}

/// RIPR-SPEC-0243 rule 15: whether some strong, pinned, exact-value assertion
/// of an oracle relation calls the owner with a literal argument that
/// provably selects the edited arm of the returned conditional.
pub(crate) fn ts_arm_change_witnessed(
    change: &TernaryArmChange,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    ts_conditional_call_witnessed(
        &ConditionalCallWitness {
            param_index: change.param_index,
            loop_exits: &change.loop_exits,
            expected_is_dead: &|expected| change.expected_is_dead(expected),
            selects: &|argument, test| {
                change.selects_changed_arm(argument, |test_path, owner_path| {
                    enum_member_guard::ts_same_enum_member(
                        test_path,
                        owner_path,
                        test,
                        owner,
                        reexport_index,
                        alias_map,
                        workspace_root,
                    )
                })
            },
        },
        owner,
        candidates,
        alias_map,
        workspace_root,
    )
}

/// RIPR-SPEC-0243 rule 15: whether some strong, pinned, exact-value assertion
/// of an oracle relation calls the owner with a literal argument that lies
/// between the old and new threshold of the returned conditional, so the
/// call returns a different arm on each version.
pub(crate) fn ts_threshold_move_witnessed(
    change: &TernaryThresholdMove,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    ts_conditional_call_witnessed(
        &ConditionalCallWitness {
            param_index: change.param_index,
            loop_exits: &change.loop_exits,
            expected_is_dead: &|expected| change.expected_is_dead(expected),
            selects: &|argument, _test| change.flips(argument),
        },
        owner,
        candidates,
        alias_map,
        workspace_root,
    )
}

/// What a returned-conditional edit needs from an assertion: the owner
/// parameter its call must set, and how a literal argument is judged.
struct ConditionalCallWitness<'a> {
    param_index: usize,
    loop_exits: &'a LoopExits,
    expected_is_dead: &'a dyn Fn(&str) -> bool,
    selects: &'a dyn Fn(&str, &TypeScriptTest) -> bool,
}

fn ts_conditional_call_witnessed(
    witness: &ConditionalCallWitness<'_>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    candidates.iter().any(|candidate| {
        let test = candidate.test;
        // A test body that declares its own owner executes that, not the owner.
        if !candidate.relation.uses_oracle()
            || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        {
            return false;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        test.assertions.iter().any(|assertion| {
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
                || !matches!(assertion.oracle_kind, OracleKind::ExactValue)
                || !assertion_expected_side_is_pinned(assertion)
            {
                return false;
            }
            let Some(observed) = assertion.observed_expression.as_deref() else {
                return false;
            };
            if assertion_is_self_comparing(assertion, observed)
                || assertion
                    .expected_value_or_variant
                    .as_deref()
                    .is_some_and(|expected| (witness.expected_is_dead)(expected))
                || witness
                    .loop_exits
                    .may_give(assertion.expected_value_or_variant.as_deref())
            {
                return false;
            }
            // The assertion observes the owner's whole result, not a wrapper
            // (`price(150) > 0`) that hides the changed value.
            let Some(arguments) =
                ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)
            else {
                return false;
            };
            let arguments =
                substitute_constant_arguments(arguments, test, owner, alias_map, workspace_root);
            arguments
                .get(witness.param_index)
                .is_some_and(|argument| (witness.selects)(argument, test))
        })
    })
}

/// RIPR-SPEC-0243 rule 15: whether some strong, pinned, exact-value assertion
/// of an oracle relation drains the owner's whole sequence
/// (`[...owner(3)]` or `Array.from(owner(3))`) from a call whose counter
/// reaches the changed loop bound.
pub(crate) fn ts_loop_bound_witnessed(
    change: &LoopBoundChange,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let compact = |text: &str| -> String { text.chars().filter(|c| !c.is_whitespace()).collect() };
    candidates.iter().any(|candidate| {
        let test = candidate.test;
        if !candidate.relation.uses_oracle()
            || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        {
            return false;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        test.assertions.iter().any(|assertion| {
            // A sequence is compared with an array, which the extractor reads
            // as a dynamic expected side; it only has to not be the owner's
            // own call, which would pass on both versions.
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
                || !matches!(assertion.oracle_kind, OracleKind::ExactValue)
            {
                return false;
            }
            let Some(observed) = assertion.observed_expression.as_deref() else {
                return false;
            };
            if assertion_is_self_comparing(assertion, observed)
                || names
                    .iter()
                    .any(|name| expected_side_calls_owner(assertion, name))
            {
                return false;
            }
            let observed = compact(observed);
            // The whole drained call: `[...owner(3)]` or `Array.from(owner(3))`.
            // The spread's dots would read as a member access to the call
            // finder, so it sees the inner call.
            let Some(call) = observed
                .strip_prefix("[...")
                .and_then(|rest| rest.strip_suffix(']'))
                .or_else(|| {
                    observed
                        .strip_prefix("Array.from(")
                        .and_then(|rest| rest.strip_suffix(')'))
                })
            else {
                return false;
            };
            // The call must be the whole drained expression.
            let Some(arguments) = ts_whole_owner_call_arguments(call, &names, owner, &receivers)
            else {
                return false;
            };
            let arguments =
                substitute_constant_arguments(arguments, test, owner, alias_map, workspace_root);
            change.reaches_bound(&arguments)
        })
    })
}

/// The input side of a row that did not witness the boundary (#5527).
///
/// Only the module-derived boundary fact can establish a miss: it holds
/// when the comparison reads a read-only owner parameter against a plain
/// integer (or a second read-only parameter) on a line that runs on every
/// call. A wrong miss is worse than no miss, so the row must also show that
/// every input the test can feed the owner is visible here, by one closed
/// rule rather than a list of excluded shapes:
///
/// - the owner module names the owner only at its declaration (no
///   recursion, mutual recursion, or self alias can re-enter it);
/// - the test reaches the owner through a direct, import-alias or namespace
///   call, and its assertion admission is `Recognized`;
/// - the test file outside every test body never names the owner, its
///   aliases or its namespace receivers, loads no module dynamically, and
///   imports nothing a hook or helper could reach the owner through: only
///   the owner's own names, owner-module namespaces, constant-shaped
///   names, and test frameworks;
/// - the test body is closed: every top-level statement is
///   `expect(<one owner call or body local>)<matcher chain>`, a `const`
///   local bound to one owner call, or a `const` integer constant;
/// - every owner call passes plain integer inputs off the boundary, with no
///   constant argument an enclosing scope or the body rebinds.
///
/// A visible owner call at the boundary is checked first: the input is
/// present (`reached_without_discriminator`) whatever else the test does.
/// Anything else the fact cannot read leaves the row unresolved.
#[allow(
    clippy::too_many_arguments,
    reason = "the row context the one caller above already holds, plus the module reading"
)]
fn row_boundary_input_activation(
    boundary_fact: Option<&TypeScriptBoundaryFact>,
    owner: &TypeScriptOwner,
    candidate: &TypeScriptRelatedCandidate<'_>,
    sibling_tests: &[TypeScriptTest],
    owner_receivers: &[String],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    module_names_owner_once: fn(&TypeScriptOwner, &Path) -> bool,
) -> TypeScriptPredicateActivation {
    let unresolved = TypeScriptPredicateActivation::Unresolved;
    let (Some(fact), Some(root)) = (boundary_fact, workspace_root) else {
        return unresolved;
    };
    let test = candidate.test;
    if !matches!(
        candidate.relation,
        TypeScriptRelationKind::DirectOwnerCall
            | TypeScriptRelationKind::ImportAliasOwnerCall
            | TypeScriptRelationKind::ImportedOwnerCall
    ) {
        return unresolved;
    }
    // A visible owner call at the boundary settles presence before any of
    // the closure rules below: the input exists, whatever else the test does.
    let alias_locals = test.imports_in_file.iter().filter(|import| {
        !import.namespace
            && import.imported.as_deref() == Some(owner.name.as_str())
            && import.local != owner.name
            && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
    });
    let reach_names = std::iter::once(owner.name.as_str())
        .chain(alias_locals.map(|import| import.local.as_str()))
        .filter(|name| !local_identifier_declared_in_test_body(&test.body_text, name));
    for name in reach_names {
        // The callback block only: a boundary-shaped call in the test's
        // title string runs nothing.
        let callback = test_callback_block(&test.body_text).unwrap_or(&test.body_text);
        for arguments in owner_call_arguments(callback, name, owner_receivers) {
            let arguments =
                substitute_constant_arguments(arguments, test, owner, alias_map, workspace_root);
            if fact.call_hits_boundary(&arguments) == Some(true) {
                return TypeScriptPredicateActivation::ReachedWithoutDiscriminator;
            }
        }
    }
    if test.assertions.is_empty()
        || test.assertion_admission != TypeScriptAssertionAdmission::Recognized
        || !module_names_owner_once(owner, root)
    {
        return unresolved;
    }
    let mut call_names = vec![owner.name.as_str()];
    for import in &test.imports_in_file {
        if import.namespace {
            if !owner_receivers.contains(&import.local) {
                return unresolved;
            }
            continue;
        }
        let names_owner =
            import.imported.as_deref() == Some(owner.name.as_str()) || import.local == owner.name;
        if names_owner {
            if !import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root) {
                return unresolved;
            }
            if import.local != owner.name {
                call_names.push(import.local.as_str());
            }
        } else if is_test_framework_source(&import.source) {
            continue;
        } else if !(is_constant_shaped_operand(&import.local)
            && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
            && ts_owner_module_constant_value(
                import.imported.as_deref().unwrap_or(&import.local),
                owner,
                workspace_root,
            )
            .is_some())
        {
            // An UPPER_CASE import from any other module may be a function,
            // getter or object that reaches the owner itself.
            return unresolved;
        }
    }
    let mut names: Vec<&str> = call_names.clone();
    names.extend(owner_receivers.iter().map(String::as_str));
    if !test_file_names_owner_only_in_test_bodies(test, sibling_tests, &names, root) {
        return unresolved;
    }
    let Some(body_constants) = closed_test_body_constants(test, &call_names, owner_receivers)
    else {
        return unresolved;
    };
    let mut calls = Vec::new();
    for name in &call_names {
        if local_identifier_declared_in_test_body(&test.body_text, name)
            || !every_owner_reference_is_a_call(&test.body_text, name, owner_receivers)
        {
            return unresolved;
        }
        calls.extend(owner_call_arguments(
            test_callback_block(&test.body_text).unwrap_or(&test.body_text),
            name,
            owner_receivers,
        ));
    }
    if calls.is_empty() {
        return unresolved;
    }
    let mut every_call_missed = true;
    for arguments in calls {
        let rebound_constant = arguments.iter().any(|argument| {
            let argument = argument.trim();
            is_constant_shaped_operand(argument)
                && (test
                    .scope_bindings
                    .iter()
                    .any(|binding| binding.name == argument)
                    || (body_constants.iter().any(|name| name == argument)
                        && test
                            .imports_in_file
                            .iter()
                            .any(|import| import.local == argument)))
        });
        if rebound_constant {
            return unresolved;
        }
        let arguments =
            substitute_constant_arguments(arguments, test, owner, alias_map, workspace_root);
        // A non-literal argument, even one the owner never reads, can be a
        // call or getter that reaches the owner with its own input.
        if !arguments
            .iter()
            .all(|argument| integer_literal_text(argument))
        {
            return unresolved;
        }
        match fact.call_hits_boundary(&arguments) {
            Some(true) => return TypeScriptPredicateActivation::ReachedWithoutDiscriminator,
            Some(false) => {}
            None => every_call_missed = false,
        }
    }
    if every_call_missed {
        TypeScriptPredicateActivation::MissedBoundary
    } else {
        unresolved
    }
}

/// `true` when `observed` is exactly one owner call (#16458): the owner
/// name, bare or behind one of its owner-module receivers, optional type
/// arguments, one argument list, and nothing before or after it.
pub(super) fn observed_is_one_owner_call_spelling(
    observed: &str,
    name: &str,
    owner_receivers: &[String],
) -> bool {
    let observed = observed.trim();
    let callee = owner_receivers
        .iter()
        .find_map(|receiver| {
            observed
                .strip_prefix(receiver.as_str())
                .and_then(|rest| rest.trim_start().strip_prefix('.'))
                .map(str::trim_start)
        })
        .unwrap_or(observed);
    if !callee.starts_with(name) {
        return false;
    }
    let after_name = callee[name.len()..].trim_start();
    let Some(after_open) = after_name
        .strip_prefix('(')
        .or_else(|| generic_owner_argument_list(callee, name)?.strip_prefix('('))
    else {
        return false;
    };
    balanced_close_offset(after_open).is_some_and(|close| after_open[close + 1..].trim().is_empty())
}

/// Test-runner modules whose imports cannot reach the owner.
pub(crate) fn is_test_framework_source(source: &str) -> bool {
    super::admission::is_runner_module_source(source)
        || matches!(source, "jest" | "node:assert" | "assert")
        || source.starts_with("node:assert/")
}

/// `true` when the word-bounded owner name occurs exactly once in the
/// owner's module (its declaration). A second occurrence may be a
/// recursive or mutually recursive call, a self alias, or a re-export that
/// lets another path re-enter the owner with a different input. A file-level
/// statement that only exports the owner under its own name
/// (`module.exports = { price }`, `export { price }`) is not counted (#17977).
pub(crate) fn owner_module_names_owner_once(owner: &TypeScriptOwner, root: &Path) -> bool {
    let Some(source) = owner_module_source(owner, root) else {
        return false;
    };
    // #17977: a file-level statement that only exports the owner under its
    // own name is the declaration's export, not a second use.
    let exported = super::owner_export_line::owner_export_line_mentions(&source, &owner.name);
    word_occurrences(&source, &owner.name) == 1 + exported
}

/// [`owner_module_names_owner_once`] with comments left out of the count
/// (#20478), read from the parsed module so comment markers inside strings,
/// templates and regexes stay counted. An unparsed module counts as before.
fn owner_module_names_owner_once_outside_comments(owner: &TypeScriptOwner, root: &Path) -> bool {
    if owner_module_names_owner_once(owner, root) {
        return true;
    }
    let Some(source) = crate::analysis::committed_source::read_source_bytes(root, &owner.file)
        .ok()
        .flatten()
        .and_then(super::decode_source_bytes)
        .map(super::bounded_read::normalize_crlf)
    else {
        return false;
    };
    let Some(code) = super::comment_whitespace_only::without_comments(&owner.file, &source) else {
        return false;
    };
    let exported = super::owner_export_line::owner_export_line_mentions(&code, &owner.name);
    word_occurrences(&code, &owner.name) == 1 + exported
}

/// [`owner_module_names_owner_once`] with the name left out of account in
/// comments and in string literals, as in `return "big";` of a function
/// `big`. A string that may name a member (`api["big"]`) still counts.
fn owner_module_names_owner_once_outside_text(owner: &TypeScriptOwner, root: &Path) -> bool {
    let Some(source) = crate::analysis::committed_source::read_source_bytes(root, &owner.file)
        .ok()
        .flatten()
        .and_then(super::decode_source_bytes)
        .map(super::bounded_read::normalize_crlf)
    else {
        return false;
    };
    let code = ts_mask_literals_and_comments_for_source_type(&source, source_type_for(&owner.file));
    let named_member = ['"', '\'', '`']
        .iter()
        .any(|quote| source.contains(&format!("[{quote}{}{quote}", owner.name)));
    let exported = super::owner_export_line::owner_export_line_mentions(&source, &owner.name);
    !named_member && word_occurrences(&code, &owner.name) == 1 + exported
}

/// #17978: [`owner_module_names_owner_once`] for an owner that shares its
/// name with a property: `price(item)` that reads `item.price`, typed
/// `item: { price: number }`. A property key in an object literal or object
/// type, and a member read off one of the owner's own stable parameters
/// inside the owner, are not uses of the owner. Every other mention still
/// counts, in literals and comments too.
fn owner_module_names_owner_once_beside_properties(
    owner: &TypeScriptOwner,
    root: &Path,
    params: &[String],
) -> bool {
    let Some(source) = owner_module_source(owner, root) else {
        return false;
    };
    let Some(owner_source) = owner.source_text.as_deref() else {
        return false;
    };
    // The owner's text must be found once, so its span is the declaration's.
    let mut spans = source.match_indices(owner_source);
    let (Some((start, _)), None) = (spans.next(), spans.next()) else {
        return false;
    };
    let masked = ts_mask_keeping_byte_offsets(&source);
    if masked.len() != source.len() {
        return false;
    }
    let stable: Vec<&str> = params
        .iter()
        .map(String::as_str)
        .filter(|param| ts_parameter_is_stable(owner_source, param))
        .collect();
    let end = start + owner_source.len();
    let inside = super::guard_entry_guard::blank_parameter_members(
        &masked[start..end],
        &owner.name,
        &stable,
    );
    let without_members = format!("{}{inside}{}", &masked[..start], &masked[end..]);
    let without_properties =
        super::guard_entry_guard::blank_object_keys(&without_members, &owner.name);
    let properties = word_occurrences(&masked, &owner.name)
        .saturating_sub(word_occurrences(&without_properties, &owner.name));
    let exported = super::owner_export_line::owner_export_line_mentions(&source, &owner.name);
    properties > 0 && word_occurrences(&source, &owner.name) == 1 + exported + properties
}

/// Read the analyzed snapshot (HEAD under a committed-history diff), the
/// same text `owner.source_text` came from.
pub(super) fn owner_module_source(owner: &TypeScriptOwner, root: &Path) -> Option<String> {
    let bytes = crate::analysis::committed_source::read_source_bytes(root, &owner.file).ok()??;
    super::decode_source_bytes(bytes).map(super::bounded_read::normalize_crlf)
}

/// Count of word-bounded occurrences of `name` in `text`.
pub(super) fn word_occurrences(text: &str, name: &str) -> usize {
    if name.is_empty() {
        return 0;
    }
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$';
    text.match_indices(name)
        .filter(|(idx, _)| {
            !text[..*idx].chars().next_back().is_some_and(is_ident)
                && !text[idx + name.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_ident)
        })
        .count()
}

/// `true` when the test file, with every test body from that file blanked
/// and import statements dropped, never names any of `names` and loads no
/// module dynamically: no hook, describe-level binding or file-level helper
/// can then feed the owner an input this row cannot see.
pub(crate) fn test_file_names_owner_only_in_test_bodies(
    test: &TypeScriptTest,
    sibling_tests: &[TypeScriptTest],
    names: &[&str],
    root: &Path,
) -> bool {
    test_file_names_owner_only_outside(test, sibling_tests, names, root, TestFileSetup::None)
}

/// [`test_file_names_owner_only_in_test_bodies`] that also tolerates a
/// file-level or describe-level `const` whose initializer is a plain literal
/// (#15261 follow-up). A primitive constant cannot be reassigned or mutated,
/// so it can never change the input a test passes the owner; an empty `{}`
/// or `[]` constant is tolerated only when nothing else in the file names it.
/// An argument that reads such a constant stays a non-literal input the
/// guard reader does not evaluate.
pub(crate) fn test_file_names_owner_only_beside_inert_constants(
    test: &TypeScriptTest,
    sibling_tests: &[TypeScriptTest],
    names: &[&str],
    root: &Path,
) -> bool {
    test_file_names_owner_only_outside(
        test,
        sibling_tests,
        names,
        root,
        TestFileSetup::LiteralConstants,
    )
}

/// The rounding reader also knows the source of named test callbacks and
/// the loop header and matching table of a resolved row.
pub(crate) fn test_file_names_owner_only_outside_inert_text(
    test: &TypeScriptTest,
    sibling_tests: &[TypeScriptTest],
    names: &[&str],
    root: &Path,
    inert_text: &[String],
) -> bool {
    test_file_names_owner_only_outside(
        test,
        sibling_tests,
        names,
        root,
        TestFileSetup::Rounding(inert_text),
    )
}

/// #17978: [`test_file_names_owner_only_beside_inert_constants`] for a file
/// whose tests call same-file assertion helpers the extractor inlined
/// (#9636). The file is read as the extractor read it: each helper call
/// replaced by the helper's assertions, and the helper declarations dropped
/// once no call of them remains.
pub(crate) fn test_file_names_owner_only_beside_inlined_helpers(
    test: &TypeScriptTest,
    sibling_tests: &[TypeScriptTest],
    names: &[&str],
    root: &Path,
) -> bool {
    test_file_names_owner_only_outside(
        test,
        sibling_tests,
        names,
        root,
        TestFileSetup::InlinedHelpers,
    )
}

enum TestFileSetup<'a> {
    None,
    LiteralConstants,
    InlinedHelpers,
    Rounding(&'a [String]),
}

/// The extractor joins a registration and its resolved callback declaration
/// with a newline. Their original slices can occur in either order. Leave the
/// file check to verify that each slice occurs exactly once.
fn named_callback_parts<'a>(body: &'a str, file_text: &str) -> Option<(&'a str, &'a str)> {
    let (registration, rest) = body.split_once("\nfunction ")?;
    let function = &body[registration.len() + 1..];
    let name = rest.split_once('(')?.0.trim();
    // The declaration and this registration must be the only mentions. In
    // particular a shared callback cannot be removed for several tests.
    (oxc_syntax::identifier::is_identifier_name(name)
        && registration.strip_suffix(')')?.rsplit_once(',')?.1.trim() == name
        && word_occurrences(file_text, name) == 2)
        .then_some((registration, function))
}

fn test_file_names_owner_only_outside(
    test: &TypeScriptTest,
    sibling_tests: &[TypeScriptTest],
    names: &[&str],
    root: &Path,
    setup: TestFileSetup<'_>,
) -> bool {
    // The test bodies come from the analyzed snapshot, so the file text is
    // read from the same one (a committed-history diff reads HEAD).
    let Some(mut file_text) =
        crate::analysis::committed_source::read_source_bytes(root, &test.file)
            .ok()
            .flatten()
            .and_then(super::decode_source_bytes)
            .map(super::bounded_read::normalize_crlf)
    else {
        return false;
    };
    if matches!(setup, TestFileSetup::InlinedHelpers) {
        let inlined =
            super::parse::parse_on_worker(&test.file, &file_text, |file, text, allocator| {
                let parsed =
                    oxc_parser::Parser::new(allocator, text, super::source_type_for(file)).parse();
                if !parsed.errors.is_empty() {
                    return None;
                }
                super::helper_inline::inlined_source_without_helpers(&parsed.program.body, text)
            });
        let Ok(Some(inlined)) = inlined else {
            return false;
        };
        file_text = inlined;
    }
    let bodies: Vec<&str> = sibling_tests
        .iter()
        .filter(|sibling| sibling.file == test.file && !sibling.body_text.is_empty())
        .map(TypeScriptTest::file_body)
        .collect();
    // Only the file spelling of the body is read below.
    let mut test_body = test.file_body();
    let mut bodies = bodies;
    let (inert_text, literal_constants) = match setup {
        TestFileSetup::None => (&[][..], false),
        TestFileSetup::LiteralConstants | TestFileSetup::InlinedHelpers => (&[][..], true),
        TestFileSetup::Rounding(rows) => {
            for index in 0..bodies.len() {
                let body = bodies[index];
                if let Some((registration, function)) = named_callback_parts(body, &file_text) {
                    if body == test_body {
                        test_body = registration;
                    }
                    bodies[index] = registration;
                    bodies.push(function);
                }
            }
            (rows, false)
        }
    };
    // Blanking a body that occurs twice would also blank its copy outside
    // the tests, hiding an owner reference there; refuse instead.
    if file_text.matches(test_body).count() != 1 {
        return false;
    }
    // #20787: blanked once per file and body set, not once per test.
    let Some(blanked) = blanked_bodies::blanked_test_file(&test.file, &file_text, &bodies, true)
    else {
        return false;
    };
    let mut source = blanked.to_string();
    for text in inert_text {
        if source.matches(text.as_str()).count() != 1 {
            return false;
        }
        source = source.replace(text.as_str(), "");
    }
    // Each import statement is gathered whole and must be exactly one named,
    // default or namespace import with nothing after its terminator; a
    // side-effect import, `import x = require(...)`, `import (...)`, or code
    // sharing the statement's lines would otherwise be dropped unseen.
    let mut import_statement: Option<String> = None;
    let mut outside_lines = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim();
        let continuing = import_statement.is_some();
        let starts_import = !continuing
            && trimmed.strip_prefix("import").is_some_and(|rest| {
                !rest.starts_with(|ch: char| {
                    crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'
                })
            });
        if !(continuing || starts_import) {
            // #17977/#17972: a file-level `(const|let|var)` binding of
            // `require('<literal>')` (or one member read off it) that the
            // import reader recorded is dropped like an import.
            if !super::static_require_binding::is_static_require_binding_line(
                line,
                &test.imports_in_file,
            ) {
                outside_lines.push(line);
            }
            continue;
        }
        let mut statement = import_statement.take().unwrap_or_default();
        statement.push(' ');
        statement.push_str(trimmed);
        match closed_import_statement(&statement) {
            Some(true) => {}
            Some(false) => return false,
            None => import_statement = Some(statement),
        }
    }
    if import_statement.is_some() {
        return false;
    }
    // Whatever remains must be inert: `describe` wrappers, their closers
    // and comments. Any other statement (a hook, a helper, a loader under
    // any spelling, a global getter) may feed the owner an input by a path
    // no name scan can see, so it refuses.
    let mut mutable_constants: Vec<&str> = Vec::new();
    for line in &outside_lines {
        if is_inert_outside_line(line) {
            continue;
        }
        match literal_constants
            .then(|| literal_constant_declaration(line))
            .flatten()
        {
            Some((_, LiteralConstant::Primitive)) => {}
            Some((name, LiteralConstant::EmptyContainer)) => mutable_constants.push(name),
            None => return false,
        }
    }
    // A mutable `{}`/`[]` constant is inert only while its declaration is
    // the one place the file names it: no test or hook can then mutate it
    // or hand it to the owner.
    if mutable_constants
        .iter()
        .any(|name| word_occurrences(&file_text, name) != 1)
    {
        return false;
    }
    // A suite title names nothing at run time (`describe('priceFor', ...)`,
    // `describe(priceFor.name, ...)`), so it is not an owner reference.
    outside_lines.retain(|line| describe_title_line(line.trim()).is_none());
    let outside = outside_lines.join("\n");
    !outside.contains("require(")
        && !outside.contains("import(")
        && names
            .iter()
            .all(|name| word_occurrences(&outside, name) == 0)
}

/// What a [`literal_constant_declaration`] binds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LiteralConstant {
    /// A number, quoted string, boolean or `null`: immutable.
    Primitive,
    /// An empty object or array literal: mutable through the binding.
    EmptyContainer,
}

/// The name and kind of a one-line `const NAME[: Type] = <literal>;` whose
/// initializer cannot run code: a numeric literal, a quoted string without
/// escapes, `true`, `false`, `null`, `{}` or `[]`. `None` for anything else,
/// including several declarators, a template literal, a missing `;`, and a
/// name that shadows `undefined`, `NaN`, `Infinity` or a test-framework call
/// the guard reader treats as a known literal or allowed call.
fn literal_constant_declaration(line: &str) -> Option<(&str, LiteralConstant)> {
    let rest = line.trim().strip_prefix("const ")?;
    let statement = rest.strip_suffix(';')?;
    let (binding, value) = statement.split_once('=')?;
    let value = value.trim();
    let (name, annotation) = match binding.split_once(':') {
        Some((name, annotation)) => (name.trim(), Some(annotation.trim())),
        None => (binding.trim(), None),
    };
    if !is_bare_identifier(name)
        || matches!(
            name,
            "undefined" | "NaN" | "Infinity" | "expect" | "assert" | "test" | "it" | "describe"
        )
    {
        return None;
    }
    if annotation.is_some_and(|annotation| {
        annotation.is_empty()
            || !annotation.chars().all(|ch| {
                crate::analysis::is_name_letter(ch)
                    || matches!(
                        ch,
                        '_' | '$' | '<' | '>' | '[' | ']' | '|' | ',' | '.' | ' '
                    )
            })
    }) {
        return None;
    }
    let kind = match value {
        "{}" | "[]" => LiteralConstant::EmptyContainer,
        "true" | "false" | "null" => LiteralConstant::Primitive,
        _ if signed_numeric_expected_value(value).is_some() => LiteralConstant::Primitive,
        _ if quoted_plain_string(value) => LiteralConstant::Primitive,
        _ => return None,
    };
    Some((name, kind))
}

/// `'...'` or `"..."` with no escape and no inner quote of either kind, so
/// the literal ends where it appears to and no second statement
/// (`'a'; x = 'b'`) can sit between its outer quotes.
fn quoted_plain_string(value: &str) -> bool {
    let Some(quote) = value.chars().next().filter(|ch| matches!(ch, '\'' | '"')) else {
        return false;
    };
    value.len() >= 2
        && value.ends_with(quote)
        && !value[1..value.len() - 1]
            .chars()
            .any(|ch| matches!(ch, '\'' | '"' | '\\' | '`'))
}

/// Whether `statement` (an `import` statement gathered so far) is one
/// complete static import: `Some(true)` for `import <clause> from '<path>'`
/// with only an optional `;` after the specifier, `Some(false)` for any
/// other shape, and `None` while the specifier has not appeared yet.
pub(super) fn closed_import_statement(statement: &str) -> Option<bool> {
    let rest = statement.trim().strip_prefix("import")?;
    let Some(open) = rest.find(['\'', '"']) else {
        // Still gathering a multi-line clause, unless it already holds code.
        return rest.contains(['(', '=', ';', '`']).then_some(false);
    };
    let head = rest[..open].trim_end();
    let Some(clause) = head.strip_suffix("from") else {
        return Some(false);
    };
    if !clause.ends_with(|ch: char| ch.is_whitespace() || ch == '}') {
        return Some(false);
    }
    let clause = clause.trim();
    let clause = clause
        .strip_prefix("type ")
        .map(str::trim)
        .unwrap_or(clause);
    if clause.is_empty()
        || !clause.chars().all(|ch| {
            oxc_syntax::identifier::is_identifier_part(ch)
                || matches!(ch, '{' | '}' | ',' | '*' | ' ')
        })
    {
        return Some(false);
    }
    let quote = rest[open..].chars().next()?;
    let after_open = &rest[open + 1..];
    let Some(close) = after_open.find(quote) else {
        return Some(false);
    };
    Some(matches!(after_open[close + 1..].trim(), "" | ";"))
}

/// `true` for a test-file line, outside every test body and import, that
/// cannot run code: blank, a `;`, a `describe('name', () => {` opener, a
/// `})`/`});` closer, or a comment line.
fn is_inert_outside_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed == ";" || matches!(trimmed, "})" | "});" | "}" | "};") {
        return true;
    }
    if trimmed.starts_with("//") {
        return true;
    }
    if trimmed.starts_with("/*") || trimmed.starts_with('*') {
        // A comment line; text after a closing `*/` would be code.
        return match trimmed.find("*/") {
            Some(end) => end + 2 == trimmed.len(),
            None => true,
        };
    }
    describe_title_line(trimmed).is_some()
}

/// The title of a line that is exactly `describe(<title>, () => {`, where
/// the title is a quoted string, a bare name or that name's `.name`.
fn describe_title_line(trimmed: &str) -> Option<&str> {
    let rest = trimmed.strip_prefix("describe(")?;
    let title_end = match rest.chars().next()? {
        quote @ ('\'' | '"') => rest[1..].find(quote)? + 2,
        _ => rest.find(',')?,
    };
    let (title, tail) = rest.split_at(title_end);
    let names_a_value = || is_bare_identifier(title.strip_suffix(".name").unwrap_or(title));
    ((title.starts_with(['\'', '"']) || names_a_value())
        && matches!(
            tail.trim(),
            ", () => {" | ", function () {" | ", function() {"
        ))
    .then_some(title)
}

/// The test body's `const` integer constant names when the body is closed:
/// its callback block holds only `expect(<one owner call or body local>)`
/// statements with a literal matcher chain, `const` locals bound to one
/// owner call, and `const NAME = <integer>` constants, each ending in `;`.
/// `None` for any other statement, nested block, or body shape.
fn closed_test_body_constants(
    test: &TypeScriptTest,
    call_names: &[&str],
    owner_receivers: &[String],
) -> Option<Vec<String>> {
    let block = test_callback_block(&test.body_text)?;
    let statements = top_level_statements(block)?;
    let mut locals: Vec<String> = Vec::new();
    let mut constants: Vec<String> = Vec::new();
    for statement in &statements {
        if let Some(rest) = statement.strip_prefix("const ") {
            let (name, value) = rest.split_once('=')?;
            let name = name.trim();
            if !is_bare_identifier(name) {
                return None;
            }
            let value = value.trim();
            let value = value.strip_prefix("await ").map(str::trim).unwrap_or(value);
            if integer_literal_text(value) {
                constants.push(name.to_string());
            } else if is_one_owner_call(value, call_names, owner_receivers) {
                locals.push(name.to_string());
            } else {
                return None;
            }
            continue;
        }
        let statement = statement
            .strip_prefix("await ")
            .map(str::trim)
            .unwrap_or(statement);
        let after_open = statement.strip_prefix("expect(")?;
        let close = balanced_close_offset(after_open)?;
        let observed = after_open[..close].trim();
        let observed = observed
            .strip_prefix("await ")
            .map(str::trim)
            .unwrap_or(observed);
        if !(is_one_owner_call(observed, call_names, owner_receivers)
            || locals.iter().any(|local| local == observed))
        {
            return None;
        }
        if !is_literal_matcher_chain(&after_open[close + 1..], &constants) {
            return None;
        }
    }
    Some(constants)
}

/// The text inside a test callback's braces (`() => { ... }`, `async () =>
/// { ... }`, `function () { ... }`), or `None` for any other shape.
pub(super) fn test_callback_block(body: &str) -> Option<&str> {
    let arrow = body.find("=>");
    let open = match arrow {
        Some(arrow) => {
            let after = body[arrow + 2..].trim_start();
            if !after.starts_with('{') {
                return None;
            }
            body.len() - after.len()
        }
        None => {
            let function = body.find("function")?;
            function + body[function..].find('{')?
        }
    };
    let inner = &body[open + 1..];
    let close = balanced_brace_close(inner)?;
    Some(&inner[..close])
}

/// Offset of the `}` closing a block whose `{` sits just before `inner`.
fn balanced_brace_close(inner: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (offset, ch) in inner.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            '}' if depth == 0 => return Some(offset),
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    None
}

/// The block's top-level statements, each terminated by `;`, trimmed.
/// `None` when the block holds a comment, a nested block statement, or
/// trailing text without a `;`.
fn top_level_statements(block: &str) -> Option<Vec<String>> {
    if block.contains("//") || block.contains("/*") {
        return None;
    }
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in block.chars() {
        if let Some(open) = quote {
            current.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => {
                quote = Some(ch);
                current.push(ch);
            }
            '(' | '[' | '{' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                current.push(ch);
            }
            ';' if depth == 0 => {
                let statement = current.trim();
                if !statement.is_empty() {
                    statements.push(statement.to_string());
                }
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    if !current.trim().is_empty() || quote.is_some() || depth != 0 {
        return None;
    }
    Some(statements)
}

/// True when `text` is one identifier (`[A-Za-z_$][A-Za-z0-9_$]*`).
pub(super) fn is_bare_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|ch| ch.is_alphabetic() || ch == '_' || ch == '$')
        && chars.all(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
}

/// A plain signed or unsigned decimal integer literal token (`-1`, `100`).
fn integer_literal_text(text: &str) -> bool {
    super::boundary_input::integer_literal(text.trim()).is_some()
}

/// `true` when `text` is exactly one owner call: a call name or an
/// owner-module namespace member, then one balanced argument list.
fn is_one_owner_call(text: &str, call_names: &[&str], owner_receivers: &[String]) -> bool {
    call_names.iter().any(|name| {
        let callee_rest = text.strip_prefix(*name).or_else(|| {
            owner_receivers.iter().find_map(|receiver| {
                text.strip_prefix(receiver.as_str())
                    .and_then(|rest| rest.strip_prefix('.'))
                    .and_then(|rest| rest.strip_prefix(*name))
            })
        });
        callee_rest
            .and_then(|rest| rest.strip_prefix('('))
            .and_then(|after_open| {
                balanced_close_offset(after_open)
                    .map(|close| after_open[close + 1..].trim().is_empty())
            })
            .unwrap_or(false)
    })
}

/// `true` when `text` (after `expect(...)`) is a matcher chain of member
/// names, each optionally called with literal arguments:
/// `.toBe(90)`, `.not.toBe(1)`, `.resolves.toEqual({ a: 1 })`.
fn is_literal_matcher_chain(text: &str, body_constants: &[String]) -> bool {
    let mut rest = text.trim();
    if rest.is_empty() {
        return false;
    }
    while !rest.is_empty() {
        let Some(after_dot) = rest.strip_prefix('.') else {
            return false;
        };
        let name_len = after_dot
            .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'))
            .unwrap_or(after_dot.len());
        if name_len == 0 {
            return false;
        }
        rest = after_dot[name_len..].trim_start();
        if let Some(after_open) = rest.strip_prefix('(') {
            let Some(close) = balanced_close_offset(after_open) else {
                return false;
            };
            if !is_literal_argument_text(&after_open[..close], body_constants) {
                return false;
            }
            rest = after_open[close + 1..].trim_start();
        }
    }
    true
}

/// `true` when `assertion` compares a literal with itself in a test that has
/// no other way to fail.
fn always_passes(test: &TypeScriptTest, assertion: &TypeScriptAssertion, observed: &str) -> bool {
    is_same_literal_equality(assertion, observed)
        && !can_fail_apart_from_assertions(&test.body_text)
}

/// `true` for an assertion that always passes: an equality matcher with the
/// same literal on both sides. String contents are masked for the literal
/// check, so `"0 items (none)"` is still a literal. An array or object literal
/// counts only under a deep matcher, since `[1] === [1]` is false.
fn is_same_literal_equality(assertion: &TypeScriptAssertion, observed: &str) -> bool {
    let deep = matches!(
        assertion.matcher.as_str(),
        "toEqual" | "toStrictEqual" | "deepEqual" | "deepStrictEqual" | "eql" | "eqls"
    );
    let scalar = matches!(
        assertion.matcher.as_str(),
        "toBe" | "equal" | "equals" | "eq" | "strictEqual" | "is"
    );
    let masked = ts_mask_literals_and_comments(observed);
    (deep || (scalar && !masked.contains(['[', '{'])))
        && !assertion.has_dynamic_matcher_arg
        && assertion
            .expected_value_or_variant
            .as_deref()
            .is_some_and(|expected| {
                normalized_token_sequence(expected) == normalized_token_sequence(observed)
            })
        && is_literal_argument_text(&masked, &[])
}

/// `true` when the test body holds a listed way to fail apart from its
/// assertions: an assertion count (`expect.assertions(1)`, `t.plan(1)`),
/// `throw`, `.fail(..)`, `.unreachable(..)`, `.ifError(..)`, `process.exit`,
/// or a call of `fail(..)`, `done(err)` or `reject(..)`.
fn can_fail_apart_from_assertions(body: &str) -> bool {
    let masked = ts_mask_literals_and_comments(body);
    let part = oxc_syntax::identifier::is_identifier_part;
    // A call of `name` as a whole word; `done()` with no argument passes.
    let called = |name: &str, needs_argument: bool| {
        masked.match_indices(name).any(|(at, _)| {
            !masked[..at].ends_with(part)
                && masked[at + name.len()..]
                    .trim_start()
                    .strip_prefix('(')
                    .is_some_and(|rest| !needs_argument || !rest.trim_start().starts_with(')'))
        })
    };
    [
        ".assertions(",
        ".hasAssertions(",
        ".plan(",
        ".fail(",
        ".unreachable(",
        ".ifError(",
        "process.exit",
    ]
    .iter()
    .any(|call| masked.contains(call))
        || called("fail", false)
        || called("done", true)
        || called("reject", false)
        || masked
            .split(|ch: char| !part(ch))
            .any(|word| word == "throw")
}

/// `true` when matcher-argument `text` holds only literals: numbers,
/// strings without interpolation, `true`/`false`/`null`/`undefined`,
/// object keys, and body `const` integers. Any other identifier may be a
/// getter or binding that reaches the owner, and any call is refused.
fn is_literal_argument_text(text: &str, body_constants: &[String]) -> bool {
    if text.contains('(') {
        return false;
    }
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$';
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if matches!(ch, '"' | '\'' | '`') {
            let mut end = index + 1;
            let mut escaped = false;
            while end < chars.len() {
                let inner = chars[end];
                if escaped {
                    escaped = false;
                } else if inner == '\\' {
                    escaped = true;
                } else if ch == '`' && inner == '$' && chars.get(end + 1) == Some(&'{') {
                    return false;
                } else if inner == ch {
                    break;
                }
                end += 1;
            }
            if end >= chars.len() {
                return false;
            }
            index = end + 1;
            continue;
        }
        if ch.is_ascii_digit() {
            while index < chars.len() && (is_ident(chars[index]) || chars[index] == '.') {
                index += 1;
            }
            continue;
        }
        if is_ident(ch) {
            let start = index;
            while index < chars.len() && is_ident(chars[index]) {
                index += 1;
            }
            let word: String = chars[start..index].iter().collect();
            let next = chars[index..].iter().find(|ch| !ch.is_whitespace());
            let literal_word = matches!(word.as_str(), "true" | "false" | "null" | "undefined");
            let previous = chars[..start].iter().rev().find(|ch| !ch.is_whitespace());
            // A key sits right after `{` or `,`; `c ? Q : d` is a read of `Q`.
            let object_key = next == Some(&':') && matches!(previous, Some('{') | Some(','));
            let body_constant = body_constants.contains(&word);
            if previous == Some(&'.') || !(literal_word || object_key || body_constant) {
                return false;
            }
            continue;
        }
        index += 1;
    }
    true
}

/// `true` when every reference to `name` in `body` is a plain call `name(`
/// with no receiver, or a call on an owner-module namespace receiver. A bare
/// reference passed as a callback (`[10, 100].map(applyDiscount)`), a
/// `.call`/`.apply`/`.bind`, a generic or optional call, a spy target string,
/// and a member access on any receiver the resolver has not placed on the
/// owner module (a `require` namespace, a dynamic import, an object) leave
/// the inputs unseen.
pub(crate) fn every_owner_reference_is_a_call(
    body: &str,
    name: &str,
    owner_receivers: &[String],
) -> bool {
    if name.is_empty() {
        return false;
    }
    body.match_indices(name).all(|(idx, _)| {
        let before = &body[..idx];
        let after = &body[idx + name.len()..];
        let is_ident = oxc_syntax::identifier::is_identifier_part;
        if before.chars().next_back().is_some_and(is_ident)
            || after.chars().next().is_some_and(is_ident)
        {
            return true;
        }
        if before.trim_end().ends_with('.') {
            let receiver = receiver_before_dot(before);
            if !owner_receivers.contains(&receiver) {
                return false;
            }
        }
        after.trim_start().starts_with('(')
    })
}

/// `true` when every word occurrence of `name` in masked `body` opens a
/// call, whatever receiver precedes it (`c.inc(1)`, `this.inc()`, `inc(1)`).
/// A method reference that is not called (`arr.map(c.inc)`, `c.inc.call(c)`,
/// `c.inc?.()`) returns `false` (#16970).
pub(crate) fn every_reference_is_a_call_on_any_receiver(body: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$';
    body.match_indices(name).all(|(idx, _)| {
        let before = &body[..idx];
        let after = &body[idx + name.len()..];
        before.chars().next_back().is_some_and(is_ident)
            || after.chars().next().is_some_and(is_ident)
            || after.trim_start().starts_with('(')
    })
}

/// The changed predicate's boundary, parsed once per finding (#5527).
pub(crate) enum TsPredicateBoundary {
    /// The changed line is not a predicate: the witness does not gate it.
    NotPredicate,
    /// An ambiguous fallback shape or a comparison the adapter cannot parse:
    /// nothing statically ties a test to the changed branch.
    Unparsed,
    /// The `left == right` discriminator, and whether it is a nullish
    /// coalesce.
    Parsed {
        left: String,
        right: String,
        nullish: bool,
    },
}

/// The changed predicate's boundary for per-row activation: not a
/// predicate, a predicate whose discriminator did not parse, or the parsed
/// `left == right` (or nullish) pair the rows are checked against.
pub(crate) fn ts_predicate_boundary(
    probe_shape: &TypeScriptProbeShape,
    line_text: &str,
) -> TsPredicateBoundary {
    // An ambiguous fallback shape (`}`, an unrecognised statement) never names
    // a behavior an assertion could be shown to observe.
    if !probe_shape.specific {
        return TsPredicateBoundary::Unparsed;
    }
    if probe_shape.family != ProbeFamily::Predicate {
        return TsPredicateBoundary::NotPredicate;
    }
    let Some((boundary, nullish)) = typescript_boundary_discriminator_with_shape(line_text) else {
        return TsPredicateBoundary::Unparsed;
    };
    let Some((left, right)) = boundary.split_once(" == ") else {
        return TsPredicateBoundary::Unparsed;
    };
    TsPredicateBoundary::Parsed {
        left: left.to_string(),
        right: right.to_string(),
        nullish,
    }
}

/// The finding-wide RIPR-SPEC-0027 boundary witness, reduced from the
/// per-row activations: a non-predicate is not gated, and otherwise some row
/// must be `Witnessed`. An unparsed boundary is witnessed only by running both
/// versions (#22299).
pub(crate) fn ts_predicate_boundary_witnessed_by_rows(
    boundary: &TsPredicateBoundary,
    activations: &[TypeScriptPredicateActivation],
) -> bool {
    match boundary {
        TsPredicateBoundary::NotPredicate => true,
        TsPredicateBoundary::Unparsed | TsPredicateBoundary::Parsed { .. } => {
            activations.contains(&TypeScriptPredicateActivation::Witnessed)
        }
    }
}

/// #4104-E2: the nullish boundary input (`null` / `undefined`) at the left
/// operand's readable position witnesses a nullish-coalescing boundary —
/// the nullish side is the only input that flips the changed fallback, so
/// for a nullish boundary this is the sole witnessing path (#4104-E2 review
/// repair): the right fallback literal is never creditable, because a
/// non-nullish call never evaluates it and behaves identically before and
/// after the change. Position and arity guards are the comparison
/// read-position rules, unchanged.
fn nullish_argument_reaches_read_argument(
    arguments: &[String],
    left: &str,
    owner: &TypeScriptOwner,
) -> bool {
    if !can_read_positional_argument(left, owner) {
        return false;
    }
    let position = comparison_read_position(left, owner);
    let readable = |idx: usize| match position {
        ReadPosition::Index(read) => idx == read,
        ReadPosition::Bounded(arity) => idx < arity,
        ReadPosition::Any => true,
        ReadPosition::Unknown => false,
    };
    arguments
        .iter()
        .enumerate()
        .any(|(idx, argument)| readable(idx) && matches!(argument.trim(), "null" | "undefined"))
}

/// A member or expression does not read a whole argument. The parser's
/// binding names include Unicode parameters outside the ASCII alias reader.
fn can_read_positional_argument(operand: &str, owner: &TypeScriptOwner) -> bool {
    let operand = operand.trim();
    is_bare_identifier(operand) || owner.params.iter().any(|name| name == operand)
}

/// The operand text a changed comparison reads, with constant-shaped operands
/// replaced by their value when the OWNER's own module declares the name
/// exactly once as an immutable integer `const` (#4104-E3). This mirrors the
/// Rust `value_resolution::named_constant` strictness: `let`/`var`, computed
/// initializers, non-integer literals, and repeated declarations all keep the
/// operand unresolved (fail closed). Constant-named ARGUMENTS resolve through
/// the test's own scope in [`substitute_constant_arguments`].
fn resolve_owner_module_boundary_constants(
    left: &str,
    right: &str,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> (String, String) {
    let resolve = |operand: &str| -> String {
        if is_boundary_literal(operand) {
            return operand.to_string();
        }
        if is_constant_shaped_operand(operand)
            && let Some(value) = ts_owner_module_constant_value(operand, owner, workspace_root)
        {
            return value;
        }
        ts_owner_module_folded_constant_value(operand, owner, workspace_root)
            .unwrap_or_else(|| operand.to_string())
    };
    (resolve(left), resolve(right))
}

/// #15358: the value of a bare module `const` the owner's module derives from
/// literal integer arithmetic (`const m = 1000 * 60; const h = m * 60;`),
/// read through the AST rules of [`super::boundary_input`]: exactly one
/// top-level immutable binding, every other occurrence a plain read, no
/// `eval`/`with`, and every step a non-negative safe integer. An owner
/// parameter of that name, any other shape and any read failure keep the
/// operand unresolved.
fn ts_owner_module_folded_constant_value(
    name: &str,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<String> {
    if !is_bare_identifier(name) || owner.params.iter().any(|param| param == name) {
        return None;
    }
    let root = workspace_root?;
    let source = super::bounded_read::normalize_crlf(super::decode_source_bytes(
        crate::analysis::committed_source::read_source_bytes(root, &owner.file).ok()??,
    )?);
    super::boundary_input::ts_module_folded_integer_constant(&owner.file, &source, name)
        .map(|value| value.to_string())
}

/// #4104-E3: replace a bare constant-shaped owner-call argument with the
/// constant's value when the test's own scope binds that name to a single
/// immutable integer declaration — a `const` in the test body, or a named
/// import resolved through the import record to a single immutable integer
/// `const` in the owner's own module. Unresolved names pass through
/// unchanged and fail the standalone-literal path exactly as before.
pub(crate) fn substitute_constant_arguments(
    arguments: Vec<String>,
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    arguments
        .into_iter()
        .map(|argument| {
            let trimmed = argument.trim();
            if is_bare_identifier(trimmed)
                && let Some(value) =
                    ts_test_scope_constant_value(trimmed, test, owner, alias_map, workspace_root)
            {
                return value;
            }
            argument
        })
        .collect()
}

/// Each bare-name argument the test's own callback binds once to a string
/// built only from literals, as its initializer spells it (#20342).
fn substitute_string_arguments(arguments: Vec<String>, test: &TypeScriptTest) -> Vec<String> {
    arguments
        .into_iter()
        .map(|argument| {
            test_body_string_constant(&test.file, &test.body_text, argument.trim())
                .unwrap_or(argument)
        })
        .collect()
}

/// A constant-shaped operand: an UPPER_CASE identifier, optionally
/// `$`-prefixed segments excluded — mirrors the Rust
/// `value_resolution::constant_operand_name` shape (leading uppercase, then
/// uppercase / digit / underscore only, no dots, no calls).
pub(crate) fn is_constant_shaped_operand(operand: &str) -> bool {
    let operand = operand.trim();
    operand.starts_with(|ch: char| ch.is_ascii_uppercase())
        && operand
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
}

/// What the OWNER's own module says about the constant `name`: its canonical
/// integer value when the module declares the name exactly once as an
/// immutable `const` with a plain integer initializer (`[export ]const NAME
/// [= :Type] = <int>;`). `let`/`var` declarations of the same name, computed
/// initializers, and repeated declarations all fail closed to `None`.
///
/// The recorded owner source covers only the owner's own span, so a
/// module-level `const` above it is not in it: when the recorded text has no
/// declaration of the name at all, the owner's file is read once through the
/// workspace root (fail-closed on any read error, and only ever for a
/// constant-shaped operand of a changed boundary).
pub(crate) fn ts_owner_module_constant_value(
    name: &str,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<String> {
    if !is_constant_shaped_operand(name) {
        return None;
    }
    if let Some(source) = owner.source_text.as_deref() {
        match scan_owner_module_constant(source, name) {
            OwnerModuleConstant::Resolved(value) => return Some(value),
            // A conflicting or opaque declaration inside the owner's own span
            // is definitive — including a nested same-name shadow, which must
            // not be rescued by the file-level fallback below (#4213 review
            // thread PRRT_kwDOSiSx0c6mVW3_).
            OwnerModuleConstant::Unresolvable => return None,
            OwnerModuleConstant::Undeclared => {}
        }
    }
    let root = workspace_root?;
    // Committed-history diffs read the owner module's HEAD content.
    let source = super::bounded_read::normalize_crlf(super::decode_source_bytes(
        crate::analysis::committed_source::read_source_bytes(root, &owner.file).ok()??,
    )?);
    match scan_owner_module_constant(&source, name) {
        OwnerModuleConstant::Resolved(value) => Some(value),
        _ => None,
    }
}

/// The outcome of scanning an owner module's text for one constant name.
enum OwnerModuleConstant {
    /// Declared exactly once as an immutable integer `const`.
    Resolved(String),
    /// Declared more than once, shadowed by a `let`/`var`, declared once
    /// with a non-integer initializer, or matched by a same-name declaration
    /// at any non-top-level scope — a shadow the changed read may actually
    /// observe instead of the top-level value (#4213 review thread
    /// PRRT_kwDOSiSx0c6mVW3_).
    Unresolvable,
    /// Not declared in the scanned text at all.
    Undeclared,
}

/// Single-pass declaration scan over one module's text. Only MODULE-LEVEL
/// (top-level) declarations can resolve the name: the scan tracks quote- and
/// comment-aware brace depth, and a same-name declaration whose first code
/// sits at any non-top-level scope is a shadow that FAILS THE SCAN CLOSED
/// (#4213 review threads PRRT_kwDOSiSx0c6mUkkL, PRRT_kwDOSiSx0c6mVW3_). The
/// changed predicate may lexically observe that local binding instead of the
/// top-level one and the line-based scan cannot prove otherwise, so a
/// top-level value is never substituted behind a shadow — no file-level
/// fallback, no witness credit. A top-level `let`/`var` rebind is equally
/// ambiguous.
fn scan_owner_module_constant(source: &str, name: &str) -> OwnerModuleConstant {
    let mut declarations = 0usize;
    let mut value: Option<String> = None;
    let mut unresolvable = false;
    let mut depth: i64 = 0;
    let mut quote: Option<char> = None;
    let mut in_block_comment = false;
    for line in source.lines() {
        // Advance the lexical state across the line; `None` means the line
        // never reaches code (a string/template or comment continuation).
        let Some(item_depth) =
            line_first_code_depth(line, &mut depth, &mut quote, &mut in_block_comment)
        else {
            continue;
        };
        let item = line.trim();
        let item = item.strip_prefix("export ").unwrap_or(item);
        // A nested line is not the module item; but a same-name declaration
        // there is a shadow of the module constant, so the scan fails closed
        // rather than credit a top-level value the changed read may not
        // observe (#4213 review thread PRRT_kwDOSiSx0c6mVW3_).
        if item_depth != 0 {
            if line_declares_binding(item, name, &["const ", "let ", "var "]) {
                return OwnerModuleConstant::Unresolvable;
            }
            continue;
        }
        if let Some(rest) = item.strip_prefix("const ") {
            let rest = rest.trim_start();
            let after_name = match rest.strip_prefix(name) {
                Some(after) if !identifier_continues(after) => after.trim_start(),
                _ => continue,
            };
            let Some((annotation, initializer)) = after_name.split_once('=') else {
                continue;
            };
            let annotation = annotation.trim();
            if !(annotation.is_empty() || annotation.starts_with(':')) {
                continue;
            }
            let initializer = initializer.trim().trim_end_matches(';').trim();
            declarations += 1;
            match numeric_literal_value(initializer) {
                Some(literal) => value = Some(literal),
                // A computed or non-integer initializer cannot resolve.
                None => unresolvable = true,
            }
            continue;
        }
        // A `let`/`var` binding of the name at the module's top level makes
        // the module-level binding ambiguous — fail closed.
        if line_declares_binding(item, name, &["let ", "var "]) {
            return OwnerModuleConstant::Unresolvable;
        }
    }
    match (declarations, unresolvable) {
        (1, false) => value.map_or(
            OwnerModuleConstant::Unresolvable,
            OwnerModuleConstant::Resolved,
        ),
        (0, _) => OwnerModuleConstant::Undeclared,
        _ => OwnerModuleConstant::Unresolvable,
    }
}

/// Advance the module scan's quote / comment / brace state across `line` and
/// return the brace depth at the line's FIRST code character — the depth that
/// decides whether a leading `const`/`let`/`var` item is module-level.
/// `None` when the line holds no code at all. String, template, and comment
/// spans never move the depth or yield a first-code depth, and a line
/// comment ends the scan; an unbalanced closer clamps at the module's top
/// level so malformed input degrades toward the pre-existing line semantics
/// rather than inventing nesting.
fn line_first_code_depth(
    line: &str,
    depth: &mut i64,
    quote: &mut Option<char>,
    in_block_comment: &mut bool,
) -> Option<i64> {
    let mut escaped = false;
    let mut first_code_depth: Option<i64> = None;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if *in_block_comment {
            if ch == '*' && chars.peek() == Some(&'/') {
                chars.next();
                *in_block_comment = false;
            }
            continue;
        }
        if let Some(open) = *quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                *quote = None;
            }
            continue;
        }
        match ch {
            '/' if chars.peek() == Some(&'/') => return first_code_depth,
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                *in_block_comment = true;
            }
            '"' | '\'' | '`' => *quote = Some(ch),
            '{' => {
                first_code_depth.get_or_insert(*depth);
                *depth += 1;
            }
            '}' => {
                first_code_depth.get_or_insert(*depth);
                *depth = (*depth - 1).max(0);
            }
            ch if !ch.is_whitespace() => {
                first_code_depth.get_or_insert(*depth);
            }
            _ => {}
        }
    }
    first_code_depth
}

/// `true` when the module item line declares `name` through one of
/// `keywords`, with whole-identifier identity (`LIMIT_X` never matches
/// `LIMIT`). At brace depth 0 this decides `let`/`var` rebinds of the module
/// constant; at nested depths it decides same-name shadows, which disqualify
/// resolution entirely (#4213 review thread PRRT_kwDOSiSx0c6mVW3_).
fn line_declares_binding(item: &str, name: &str, keywords: &[&str]) -> bool {
    keywords.iter().any(|keyword| {
        item.strip_prefix(keyword).is_some_and(|rest| {
            rest.trim_start()
                .strip_prefix(name)
                .is_some_and(|after| !identifier_continues(after))
        })
    })
}

/// `true` when the text right after a matched name continues the identifier
/// (alphanumeric, `_`, or `$`), i.e. the match was a longer identifier.
fn identifier_continues(after: &str) -> bool {
    after
        .chars()
        .next()
        .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
}

/// The value the TEST's scope binds `name` to, for constant-named owner-call
/// arguments (#4104-E3): a single immutable `const NAME = <int>;` in the test
/// body, or — when the body does not declare the name at all — a single named
/// import whose module resolves to the owner's own file and whose declaration
/// there is a single immutable integer `const`. Any `let`/`var`, a repeated
/// declaration, or a non-integer initializer fails closed.
fn ts_test_scope_constant_value(
    name: &str,
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<String> {
    if !is_bare_identifier(name) {
        return None;
    }
    if is_constant_shaped_operand(name) {
        let (const_value, shadowed) = scan_test_body_constant_declarations(&test.body_text, name);
        if const_value.is_some() || shadowed {
            return const_value;
        }
    }
    // #10707, #10706: the callback's own single immutable local (any
    // spelling), decided on the token stream. A declaration or binding it
    // refuses is never rescued by an outer scope.
    match test_body_integer_constant(&test.file, &test.body_text, name) {
        BodyConstant::Resolved(value) => return Some(value),
        BodyConstant::Refused => return None,
        BodyConstant::Undeclared => {}
    }
    // No test-body declaration: resolve through the import record to the
    // owner's own module. Ambiguous or unrelated imports fail closed.
    let imports: Vec<&TypeScriptImport> = test
        .imports_in_file
        .iter()
        .filter(|import| !import.namespace && import.local == name)
        .collect();
    if imports.is_empty() {
        // #10707, #10706: a module-level constant of the test file itself.
        return test_file_integer_constant(test, name, workspace_root);
    }
    if imports.len() != 1 || !is_constant_shaped_operand(name) {
        return None;
    }
    let import = imports[0];
    if !import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root) {
        return None;
    }
    let imported_name = import.imported.as_deref().unwrap_or(&import.local);
    ts_owner_module_constant_value(imported_name, owner, workspace_root)
}

/// Scan the test body for declarations of `name`. Returns the single
/// immutable `const` initializer's canonical value (when exactly one `const`
/// declaration exists and no `let`/`var` shadows it) and whether any
/// disqualifying shadow exists. Mirrors the #4095 one-hop conservatism:
/// whole-word identity, a single `=`, and an initializer read only up to the
/// next `;` or newline.
fn scan_test_body_constant_declarations(body: &str, name: &str) -> (Option<String>, bool) {
    let mut const_value: Option<String> = None;
    let mut const_count = 0usize;
    let mut shadowed = false;
    for keyword in ["const", "let", "var"] {
        let needle = format!("{keyword} ");
        let mut search_from = 0;
        while let Some(pos) = body[search_from..].find(&needle) {
            let abs = search_from + pos + needle.len();
            let rest = &body[abs..];
            if let Some(after_name) = rest.strip_prefix(name)
                && !identifier_continues(after_name)
                && !match_is_inside_comment(body, abs)
            {
                let after_name = after_name.trim_start();
                if keyword != "const" {
                    // Any `let`/`var` binding of the name disqualifies
                    // resolution (mutable or shadowing scope).
                    shadowed = true;
                } else if let Some(after_eq) = after_name.strip_prefix('=')
                    && after_eq.strip_prefix('=').is_none()
                    && !after_name.starts_with('>')
                {
                    let initializer = after_eq
                        .split([';', '\n'])
                        .next()
                        .unwrap_or("")
                        .trim()
                        .trim_end_matches(';')
                        .trim();
                    const_count += 1;
                    const_value = numeric_literal_value(initializer);
                }
            }
            search_from = abs.max(search_from + 1);
        }
    }
    if const_count != 1 || shadowed {
        return (None, shadowed || const_count > 1);
    }
    (const_value, false)
}

pub(super) struct ObservedInitializer {
    pub(super) text: String,
    pub(super) normalized_call: bool,
}

/// The initializer of the one visible, unchanged local read by the assertion.
/// The generic call relation and the boundary witness must follow the same
/// binding, including the reassignment and escape checks (#19354).
pub(super) fn observed_local_initializer(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
) -> Option<ObservedInitializer> {
    let observed = assertion.observed_expression.as_deref()?;
    let ident = observed.trim();
    let ident_bytes = ident.as_bytes();
    let ident_is_bare = !ident_bytes.is_empty()
        && ((ident_bytes[0].is_ascii_alphabetic() || !ident_bytes[0].is_ascii())
            || ident_bytes[0] == b'_'
            || ident_bytes[0] == b'$')
        && ident_bytes.iter().all(|&b| is_ident_byte(b));
    if !ident_is_bare {
        return None;
    }
    let body_text = test.body_text.as_str();
    // Scope table and declaration offsets come from the landed #4117 lexical
    // walk, so the resolver reuses its scope intervals instead of
    // re-deriving brace scoping.
    let scan = scan_body_lexical_facts(body_text, ident);
    let init = single_local_initializer(test, ident)?;
    // #7497: a local the test rewrites (`bo.adult = true`,
    // `Object.assign(bo, ...)`) or escapes to a non-assertion call
    // (`fix(bo)`) observes the test's own write rather than the owner call.
    if ts_test_local_is_mutated(test, ident) {
        return None;
    }
    let assertion_uses =
        assertion_observed_use_offsets(test, assertion, ident, &scan, init.observer)?;
    let declaration_scope = innermost_scope_containing(&scan.scopes, init.name_start);
    if !assertion_uses
        .iter()
        .all(|use_offset| declaration_scope_binds(declaration_scope, *use_offset))
    {
        return None;
    }
    let call = super::local_initializer::normalized_call(test, &init.initializer);
    Some(ObservedInitializer {
        normalized_call: call.is_some(),
        text: call.unwrap_or(init.initializer),
    })
}

/// #4104-E1: the argument lists of the owner call that a bare-local observed
/// expression aliases through its single initializer — `const result =
/// applyDiscount(100); expect(result).toBe(90)`. One hop only, and the
/// initializer must BE the owner call. Strip `await` to find the arguments,
/// retaining whether the test awaited the result. A receiver-qualified
/// call must resolve through `owner_receivers`, the call must start
/// at the initializer and span it whole (a wrapper around the owner call, or
/// a derivation like `applyDiscount(50) * 2`, fails closed), and exactly one
/// declaration of the local may exist — a `let` that is later reassigned also
/// fails closed. All owner-identity rules (shadow guard, receiver resolution)
/// run inside the reused [`owner_call_arguments`].
///
/// Lexical visibility (#4213 review thread PRRT_kwDOSiSx0c6mUkkO): the sole
/// declaration binds the assertion's read only when the read sits inside the
/// declaration's own scope, with the SAME scope semantics as the landed
/// #4117 shadow walk — a top-level declaration binds the whole body, a
/// declaration inside a nested block binds only that block's interval. An
/// outer assertion on an imported `result` is therefore never attributed to
/// a nested helper's same-named `const result = applyDiscount(100)`.
///
/// #7497: a local the test rewrites or escapes ([`ts_test_local_is_mutated`])
/// observes the test's own write, so the one-hop credit stays unavailable.
fn ts_observed_local_owner_call_arguments(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    owner_name: &str,
    owner_receivers: &[String],
) -> Option<(Vec<String>, CallResult)> {
    let value = observed_local_initializer(test, assertion)?;
    let initializer = observed_without_comments(&value.text);
    let awaited = initializer.trim().strip_prefix("await ");
    let stripped = awaited.unwrap_or(&initializer).trim();
    // The initializer must be one owner call spanning the whole text. A call
    // nested in its arguments (`price(price(6000, 0), 7)`, #7470) is allowed:
    // the matches come back in text order and the span check below pins the
    // first one as the outermost call, whose arguments the assertion observes.
    let argument_lists = owner_call_arguments(stripped, owner_name, owner_receivers);
    if argument_lists.is_empty() {
        return None;
    }
    let after_name = if let Some(rest) = stripped.strip_prefix(owner_name) {
        rest
    } else {
        let mut found: Option<&str> = None;
        for receiver in owner_receivers {
            if let Some(rest) = stripped.strip_prefix(&format!("{receiver}.{owner_name}")) {
                found = Some(rest);
                break;
            }
        }
        found?
    };
    // `pick<number>(2)` (#6655): the parser-confirmed type arguments sit
    // between the name and the argument list, as `owner_call_arguments`
    // already reads them.
    let callee = stripped.get(stripped.len() - after_name.len() - owner_name.len()..)?;
    let after_open = after_name
        .trim_start()
        .strip_prefix('(')
        .or_else(|| generic_owner_argument_list(callee, owner_name)?.strip_prefix('('))?;
    let close = balanced_close_offset(after_open)?;
    if !after_open[close + 1..].trim().is_empty() {
        return None;
    }
    Some((
        argument_lists.into_iter().next()?,
        CallResult::unwrapped(awaited.is_some()),
    ))
}

fn is_ident_byte(b: u8) -> bool {
    (b.is_ascii_alphanumeric() || !b.is_ascii()) || b == b'_' || b == b'$'
}

/// A sole direct `expect` has a parsed read offset. Bind it to this
/// assertion's line even if its argument wraps onto the next line.
/// Other shapes keep the conservative same-line lexical check.
fn assertion_observed_use_offsets(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    ident: &str,
    scan: &BodyLexicalScan,
    observer: Option<(usize, usize)>,
) -> Option<Vec<usize>> {
    let line_index = assertion.line.checked_sub(test.line)?;
    let body = test.body_text.as_str();
    if let Some((call, arg)) = observer
        && test.assertions.len() == 1
        && assertion.observed_start.is_some()
        && body.get(call..arg)?.contains('\n')
        && body.get(arg..arg.checked_add(ident.len())?) == Some(ident)
        && body.get(..call)?.bytes().filter(|&b| b == b'\n').count() == line_index
    {
        return Some(vec![arg]);
    }
    let mut line_start = 0usize;
    let mut line_text: Option<&str> = None;
    for (idx, line) in body.split('\n').enumerate() {
        if idx == line_index {
            line_text = Some(line);
            break;
        }
        line_start += line.len() + 1;
    }
    let line_text = line_text?;
    let mut uses = Vec::new();
    let mut search_from = 0usize;
    while let Some(pos) = line_text[search_from..].find(ident) {
        let abs = line_start + search_from + pos;
        search_from += pos + ident.len();
        let after = abs + ident.len();
        let followed_by_identifier = body
            .get(after..)
            .and_then(|rest| rest.chars().next())
            .is_some_and(is_javascript_identifier_char);
        if followed_by_identifier
            || !has_member_call_boundary(body, abs)
            || line_prefix_looks_like_comment_or_string(body, abs)
            || inside_block_comment(body, abs)
            || scan
                .declarations
                .iter()
                .any(|declaration| declaration.name_start == abs)
        {
            continue;
        }
        uses.push(abs);
    }
    (!uses.is_empty()).then_some(uses)
}

/// The single `const`/`let` initializer of `ident` in the body, or `None`
/// when the name is not declared exactly once through a single `=`.
pub(super) struct SingleLocalInitializer {
    pub(super) initializer: String,
    observer: Option<(usize, usize)>,
    /// Byte offset of the declared name token — the position whose enclosing
    /// brace scope decides lexical visibility (#4213 thread
    /// PRRT_kwDOSiSx0c6mUkkO).
    name_start: usize,
}

pub(super) fn single_local_initializer(
    test: &TypeScriptTest,
    ident: &str,
) -> Option<SingleLocalInitializer> {
    let body = test.body_text.as_str();
    let body_bytes = body.as_bytes();
    let mut declarations: Vec<SingleLocalInitializer> = Vec::new();
    let mut search_from = 0;
    while let Some(pos) = body[search_from..].find(ident) {
        let abs = search_from + pos;
        let before_ok = abs == 0 || !is_ident_byte(body_bytes[abs - 1]);
        let after = abs + ident.len();
        let after_ok = after >= body.len() || !is_ident_byte(body_bytes[after]);
        search_from = after.max(abs + 1);
        if !(before_ok && after_ok) {
            continue;
        }
        if match_is_inside_comment(body, abs) {
            continue;
        }
        // Declaration keyword context: the trimmed text before the identifier
        // must END with the keyword, itself not part of a longer identifier
        // (`outlet result` never matches `let`).
        let prefix = body[..abs].trim_end();
        let keyword_starts = |tail: &str| -> bool {
            let start = match prefix.len().checked_sub(tail.len()) {
                Some(start) => start,
                None => return false,
            };
            (start == 0 || !is_ident_byte(prefix.as_bytes()[start - 1])) && prefix.ends_with(tail)
        };
        let is_const_decl = keyword_starts("const");
        let is_mutable_decl = keyword_starts("let") || keyword_starts("var");
        if !is_const_decl && !is_mutable_decl {
            continue;
        }

        let mut cursor = after;
        while cursor < body.len() && body_bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        // A single `=`: reject `==` / `=>` and compound assignments.
        if cursor >= body.len()
            || body_bytes[cursor] != b'='
            || body_bytes.get(cursor + 1) == Some(&b'=')
            || body_bytes.get(cursor + 1) == Some(&b'>')
        {
            continue;
        }
        let rhs_start = cursor + 1;
        let parsed = super::local_initializer::initializer(test, abs)?;
        let initializer = body.get(rhs_start..parsed.end)?.to_string();
        declarations.push(SingleLocalInitializer {
            initializer,
            observer: parsed.observer,
            name_start: abs,
        });
    }
    if declarations.len() != 1 {
        return None;
    }
    declarations.into_iter().next()
}

/// The text of [`single_local_initializer`]. The caller judges whether the
/// local is written or handed on afterwards.
pub(super) fn ts_single_initializer(test: &TypeScriptTest, ident: &str) -> Option<String> {
    single_local_initializer(test, ident).map(|declaration| declaration.initializer)
}

/// Crude comment guard for declaration scans: `true` when the byte offset's
/// line is preceded on the same line by a `//` marker, or the line continues
/// a block comment (`* ...`), so commented-out declarations never resolve.
/// Fail-closed direction: a skipped real declaration only withholds credit.
fn match_is_inside_comment(body: &str, abs: usize) -> bool {
    let line_start = body[..abs].rfind('\n').map(|idx| idx + 1).unwrap_or(0);
    let prefix = &body[line_start..abs];
    prefix.contains("//") || prefix.trim_start().starts_with('*')
}

/// #7497: `true` when the test body mutates or escapes the bare local
/// `ident`, so an assertion on the bare local observes the test's own write
/// rather than the owner call (`bo.adult = true`,
/// `bo["adult"] = true`, `bo!["adult"] = true`,
/// `Object.assign(bo, { adult: true })`, `Object["assign"](bo, ...)`, or
/// `fix(bo)` / `this.fix(bo)` / `fix<Profile>(bo)` that sets `p.adult`).
///
/// Fail-closed: a member write, a `delete` of the local, or passing the
/// local to any call other than the test's own assertions withholds the
/// whole-result credit — including a pass to a pure helper, which is
/// statically indistinguishable from the mutating `fix(bo)` shape, and a
/// callee whose name does not statically resolve (computed
/// `Object["assign"](...)`, parenthesized `(mutate)(bo)`), whose argument
/// list alone then decides. The scan runs over
/// [`ts_mask_literals_and_comments`] output, so strings and comments never
/// count as writes or calls. A bare read (`expect(bo)`, `bo.tags`,
/// `{ ...bo }`) is not a mutation.
///
/// The scan is position-blind: a write anywhere in the body refuses the
/// credit, including a write textually AFTER the assertion. That is
/// deliberate: JavaScript hoists function declarations, so textual order
/// does not prove execution order (`hoisted(); expect(bo)…; function
/// hoisted() { bo.adult = true; }`), and sound write-order analysis needs
/// control flow this guard does not model. The refusal lands in the
/// conservative `weakly_exposed` direction.
///
/// The asserting call itself is exempt: `expect(...)` by root name, the
/// `test(...)` / `it(...)` / `specify(...)` / `describe(...)` registration
/// wrapper (whose argument list trivially contains the local, since
/// `body_text` is the registration call's own source slice), and any call
/// whose final member names a recorded assertion matcher of the test
/// (`t.is(bo, 3)`, `assert.deepStrictEqual(bo, ...)`), or any `*.expect`
/// callee (`chai.expect(bo)`; an aliased `expect` import reads as the
/// local name and stays withheld). Residual over-credit: a non-assertion
/// call that happens to share an assertion matcher's name (a helper
/// literally named `is` in an AVA test, a custom `x.expect` helper) is
/// still credited, as are exotic write shapes the occurrence scan does
/// not model (destructuring-target writes like `[bo.x] = ...`,
/// `for (bo.x of ...)` rebinding).
fn ts_test_local_is_mutated(test: &TypeScriptTest, ident: &str) -> bool {
    fn is_ident_char(c: char) -> bool {
        crate::analysis::is_name_letter(c) || c == '_' || c == '$'
    }
    fn ident_len(s: &str) -> usize {
        s.chars()
            .take_while(|c| is_ident_char(*c))
            .map(char::len_utf8)
            .sum()
    }
    fn contains_ident(text: &str, ident: &str) -> bool {
        text.match_indices(ident).any(|(at, _)| {
            let before_ok = text[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !is_ident_char(c));
            let after_ok = text[at + ident.len()..]
                .chars()
                .next()
                .is_none_or(|c| !is_ident_char(c));
            before_ok && after_ok
        })
    }
    /// The slice after the `]` matching the `[` that `after_open` follows,
    /// or `None` when it never closes. Depth counts every bracket kind (as
    /// in [`ts_is_one_argument_list`]); a closer of another kind fails
    /// instead of mis-splitting.
    fn bracket_tail(after_open: &str) -> Option<&str> {
        let mut depth = 1usize;
        for (index, c) in after_open.char_indices() {
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        if c != ']' {
                            return None;
                        }
                        return Some(&after_open[index + c.len_utf8()..]);
                    }
                }
                _ => {}
            }
        }
        None
    }
    /// The `(root, last)` callee chain of the call opening at byte offset
    /// `open` (`(fix, fix)` in `fix(bo)`, `(console, log)` in
    /// `console.log(bo)`, `(expect, poll)` in `expect.poll(bo)`), or `None`
    /// when the paren opens no resolvable call (grouping, a keyword
    /// condition, a missing callee, a computed/parenthesized callee — the
    /// caller decides what an unresolvable prefix means). One balanced
    /// TypeScript type-argument list is skipped (`fix<Profile>(bo)` still
    /// resolves `(fix, fix)`). Member punctuation (`?.`, `!.`) and
    /// surrounding whitespace are skipped; a spread or double dot is not a
    /// call. `chars` is the precomputed `masked.char_indices()` table so
    /// repeated paren scans do not re-collect the whole body.
    fn call_callee(chars: &[(usize, char)], open: usize) -> Option<(String, String)> {
        let mut idx = chars.binary_search_by_key(&open, |(off, _)| *off).ok()?;
        let mut segments: Vec<String> = Vec::new();
        // The finished chain, nearest-paren-first: `segments[0]` is the
        // final member (`last`), the final element is the chain root.
        let finish = |segments: &[String]| -> Option<(String, String)> {
            if segments.is_empty() {
                return None;
            }
            Some((
                segments.last().cloned().unwrap_or_default(),
                segments.first().cloned().unwrap_or_default(),
            ))
        };
        loop {
            while idx > 0 && chars[idx - 1].1.is_whitespace() {
                idx -= 1;
            }
            let mut start = idx;
            while start > 0 && is_ident_char(chars[start - 1].1) {
                start -= 1;
            }
            if start == idx {
                // TypeScript type arguments (`fix<Profile>(bo)`): skip one
                // balanced `<...>` list directly before the paren and
                // resume at the callee name. Only a balanced list whose
                // left edge touches an identifier qualifies; anything else
                // stays unresolvable.
                if segments.is_empty() && idx >= 1 && chars[idx - 1].1 == '>' {
                    let mut depth = 0usize;
                    let mut j = idx;
                    while j > 0 {
                        j -= 1;
                        match chars[j].1 {
                            '>' => depth += 1,
                            '<' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    if depth == 0 && j > 0 && is_ident_char(chars[j - 1].1) {
                        idx = j;
                        continue;
                    }
                }
                // No identifier directly before the paren: allow an
                // optional-call punctuator (`fix?.(bo)`) and stop otherwise.
                if idx >= 2 && chars[idx - 1].1 == '.' && matches!(chars[idx - 2].1, '?' | '!') {
                    idx -= 2;
                    continue;
                }
                return finish(&segments);
            }
            segments.push(chars[start..idx].iter().map(|(_, c)| *c).collect());
            idx = start;
            while idx > 0 && chars[idx - 1].1.is_whitespace() {
                idx -= 1;
            }
            if idx > 0 && chars[idx - 1].1 == '.' {
                let dots = [1usize, 2, 3]
                    .into_iter()
                    .take_while(|k| idx >= *k && chars[idx - *k].1 == '.')
                    .count();
                if dots != 1 {
                    return None;
                }
                idx -= 1;
                if idx > 0 && matches!(chars[idx - 1].1, '?' | '!') {
                    idx -= 1;
                }
                continue;
            }
            return finish(&segments);
        }
    }
    /// The `(args_start, args_end)` byte span of the call opening at `open`,
    /// or `None` when the parens never balance. Counts every bracket kind
    /// (as in [`ts_is_one_argument_list`]).
    fn call_args_span(masked: &str, open: usize) -> Option<(usize, usize)> {
        let mut depth = 0usize;
        let mut start = None;
        for (rel, c) in masked[open..].char_indices() {
            let index = open + rel;
            match c {
                '(' | '[' | '{' => {
                    if index == open {
                        start = Some(open + 1);
                    }
                    depth += 1;
                }
                ')' | ']' | '}' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        if c != ')' {
                            return None;
                        }
                        return Some((start?, index));
                    }
                }
                _ => {}
            }
        }
        None
    }
    if ident.is_empty() {
        return false;
    }
    // A parameter in an erased signature like `f(n: number): number`
    // cannot pass a same-named local to a function. Check for writes and
    // escapes in the same execution view used to resolve the initializer.
    let body = test.reach_body_text.as_deref().unwrap_or(&test.body_text);
    let masked = ts_mask_literals_and_comments(body);
    // Whole-word offsets of `ident` in the masked body.
    let mut occurrences = Vec::new();
    let mut from = 0usize;
    while from < masked.len() {
        let Some(rel) = masked[from..].find(ident) else {
            break;
        };
        let at = from + rel;
        let before_ok = masked[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !is_ident_char(c));
        let after_ok = masked[at + ident.len()..]
            .chars()
            .next()
            .is_none_or(|c| !is_ident_char(c));
        if before_ok && after_ok {
            occurrences.push(at);
        }
        from = at + ident.len();
    }
    const COMPOUND_ASSIGNMENTS: [&str; 15] = [
        "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "**=", "<<=", ">>=", ">>>=", "||=", "&&=",
        "??=",
    ];
    for &at in &occurrences {
        // `++bo.x` and `--bo.x` rewrite the object, and `delete bo.x`
        // removes the field.
        let before = masked[..at].trim_end();
        if before.ends_with("++") || before.ends_with("--") {
            return true;
        }
        if before
            .rsplit(|c: char| !is_ident_char(c))
            .next()
            .is_some_and(|word| word == "delete")
        {
            return true;
        }
        // A member chain (`bo.a`, `bo?.a`, `bo["a"]`) ending in a write. A
        // bare read (`bo.tags`, `{ ...bo }`) chains to a non-write and
        // stays credited.
        let mut rest = &masked[at + ident.len()..];
        let mut chained = false;
        loop {
            let trimmed = rest.trim_start();
            if trimmed.starts_with("...") {
                break;
            }
            if let Some(after) = trimmed
                .strip_prefix("?.")
                .or_else(|| trimmed.strip_prefix("!."))
            {
                let after = after.trim_start();
                let len = ident_len(after);
                if len == 0 {
                    break;
                }
                rest = &after[len..];
                chained = true;
            } else if let Some(after) = trimmed.strip_prefix('.') {
                let after = after.trim_start();
                let len = ident_len(after);
                if len == 0 {
                    break;
                }
                rest = &after[len..];
                chained = true;
            } else if let Some(after) = trimmed
                .strip_prefix('!')
                .filter(|after| after.starts_with('['))
            {
                // A TypeScript non-null assertion before computed access
                // (`bo!['adult'] = true`) chains into the same bracket; a
                // `!` followed by anything else is a negation, not a chain.
                rest = after;
                chained = true;
            } else if let Some(after) = trimmed.strip_prefix('[') {
                let Some(tail) = bracket_tail(after) else {
                    break;
                };
                rest = tail;
                chained = true;
            } else {
                break;
            }
        }
        if chained {
            let trimmed = rest.trim_start();
            if let Some(after_eq) = trimmed.strip_prefix('=')
                && !after_eq.starts_with('=')
                && !after_eq.starts_with('>')
            {
                return true;
            }
            if COMPOUND_ASSIGNMENTS
                .iter()
                .any(|op| trimmed.starts_with(op))
                || trimmed.starts_with("++")
                || trimmed.starts_with("--")
            {
                return true;
            }
        }
        // A bare write to the binding itself (`bo = ...`, `bo += ...`,
        // `bo++`): the initializer's value is gone even though no member
        // chain is involved. Declarations (`const bo = ...`,
        // `function bo`, `type bo = ...`), comparisons (`==`), arrows
        // (`bo => ...`), and keys/labels/annotations are not writes.
        // A same-named property such as `o.r = 1` never replaces a
        // local `r`. Keep a spread/rest target on the conservative path.
        if !chained && (!before.ends_with('.') || before.ends_with("...")) {
            let prev_word = masked[..at]
                .trim_end()
                .rsplit(|c: char| !is_ident_char(c))
                .next()
                .unwrap_or_default();
            const DECLARATION_KEYWORDS: [&str; 5] = ["const", "let", "var", "function", "type"];
            if !DECLARATION_KEYWORDS.contains(&prev_word) {
                let after = rest.trim_start();
                let plain_assign = after.starts_with('=') && !after[1..].starts_with(['=', '>']);
                if plain_assign
                    || COMPOUND_ASSIGNMENTS.iter().any(|op| after.starts_with(op))
                    || after.starts_with("++")
                    || after.starts_with("--")
                {
                    return true;
                }
            }
        }
    }
    // Control and operator keywords whose paren is not a call (`if (bo)`,
    // `typeof(bo)`); `delete` is deliberately absent — `delete(bo.x)`
    // mutates the object and is refused below.
    const CALL_KEYWORDS: [&str; 32] = [
        "if",
        "for",
        "while",
        "switch",
        "catch",
        "with",
        "function",
        "class",
        "return",
        "throw",
        "typeof",
        "void",
        "new",
        "in",
        "of",
        "instanceof",
        "else",
        "do",
        "case",
        "try",
        "finally",
        "var",
        "let",
        "const",
        "import",
        "export",
        "default",
        "extends",
        "await",
        "yield",
        "debugger",
        "this",
    ];
    // Test-registration wrappers (`test(...)`, `it(...)`, `specify(...)`,
    // `describe(...)` and its `context` / `suite` aliases, including dotted
    // forms like `test.serial(...)` whose chain root is still the runner):
    // `body_text` is the exact source slice of the registration call, so
    // its argument list trivially contains the local. The wrapper itself is
    // not an escape; the calls inside it are still scanned one by one below.
    const WRAPPER_CALLEES: [&str; 6] = ["test", "it", "specify", "describe", "context", "suite"];
    let matchers: Vec<&str> = test
        .assertions
        .iter()
        .flat_map(|assertion| {
            // A check read as another one (`assert.ok(bad)` as
            // `strictEqual`) is still spelled as the test writes it.
            let written = assertion
                .rendered_call
                .as_deref()
                .and_then(|call| call.split('(').next())
                .and_then(|callee| callee.rsplit('.').next());
            [Some(assertion.matcher.as_str()), written]
        })
        .flatten()
        .collect();
    // One shared char table for every paren scan below: `call_callee`
    // locates each `(` by offset instead of re-collecting the whole body
    // once per paren.
    let chars: Vec<(usize, char)> = masked.char_indices().collect();
    let mut search_from = 0usize;
    while let Some(rel) = masked[search_from..].find('(') {
        let open = search_from + rel;
        search_from = open + 1;
        let Some((root, last)) = call_callee(&chars, open) else {
            // No resolvable callee name. A `]` or `)` directly before the
            // paren is still a call — a computed callee
            // (`Object['assign'](bo, ...)`) or a parenthesized one
            // (`(mutate)(bo)`) — so the argument list alone decides,
            // fail-closed: the local's presence in the arguments escapes,
            // and no matcher exemption can apply because the callee name
            // is unreadable through the masked literal. Any other
            // unresolvable prefix (`(bo) => ...` grouping, a stray
            // punctuator) opens no call at all.
            let before = masked[..open].chars().next_back();
            if !matches!(before, Some(']') | Some(')')) {
                continue;
            }
            let Some((args_start, args_end)) = call_args_span(&masked, open) else {
                continue;
            };
            // A computed method definition (`['key'](bo) { ... }`) is not
            // a call: the closer is followed by its body block.
            if masked[args_end + 1..].trim_start().starts_with('{') {
                continue;
            }
            if contains_ident(&masked[args_start..args_end], ident) {
                return true;
            }
            continue;
        };
        // Control-keyword roots are reads (`if (bo)`, `typeof(bo)`) — but
        // only while the keyword IS the whole callee. A member call rooted
        // in one (`this.fix(bo)`) is an ordinary escape and must reach the
        // argument check below.
        if root == "expect"
            || last == "expect"
            || WRAPPER_CALLEES.contains(&root.as_str())
            || (root == last && CALL_KEYWORDS.contains(&root.as_str()))
        {
            continue;
        }
        let Some((args_start, args_end)) = call_args_span(&masked, open) else {
            continue;
        };
        // A definition (`bo() {}`, `function bo() {}`) is not a call: the
        // closer is followed by its body block.
        if masked[args_end + 1..].trim_start().starts_with('{') {
            continue;
        }
        // The local as receiver root (`bo.sort()`) or as a call argument
        // escapes, unless the call is the test's own assertion
        // (`t.is(bo, 3)` names its matcher).
        if root == ident || contains_ident(&masked[args_start..args_end], ident) {
            if matchers.iter().any(|matcher| *matcher == last) {
                continue;
            }
            return true;
        }
    }
    false
}

/// Expected-side guard (#4102): a dynamically resolved expected side
/// (`toBe(buildExpected())`) cannot tie the assertion to a concrete boundary
/// outcome, so it can never witness. An unset expected value with no dynamic
/// marker simply carries no matcher-argument facts; the deeper expected-side
/// guards (self-comparing tautology, dead expected) decide on what is
/// checkable rather than guessing.
pub(super) fn assertion_expected_side_is_pinned(assertion: &TypeScriptAssertion) -> bool {
    !assertion.has_dynamic_matcher_arg
}

/// #4102 shape 5: a self-comparing assertion (`expect(applyDiscount(100))
/// .toBe(applyDiscount(100))`) is a tautology — it passes under both sides of
/// the changed comparison and can never discriminate. Compared with
/// whitespace stripped so formatting alone cannot hide the tautology.
fn assertion_is_self_comparing(assertion: &TypeScriptAssertion, observed: &str) -> bool {
    let Some(expected) = assertion.expected_value_or_variant.as_deref() else {
        return false;
    };
    let normalize =
        |text: &str| -> String { text.chars().filter(|ch| !ch.is_whitespace()).collect() };
    normalize(expected) == normalize(observed)
}

/// A leading spread leaves every argument position unknown, even after
/// table row substitution. A later spread preserves the fixed prefix and
/// may have no bearing on the changed comparison (#11256).
fn ts_observes_leading_spread_call(
    candidate: &TypeScriptRelatedCandidate<'_>,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let test = candidate.test;
    if !candidate.relation.uses_oracle()
        || !test.body_text.contains("...")
        || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
    {
        return false;
    }
    let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
    let receivers = unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
    test.assertions.iter().any(|assertion| {
        assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
            && ts_oracle_kind_matches_seam(&assertion.oracle_kind, &ProbeFamily::Predicate)
            && ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)
                .is_some_and(|args| args.first().is_some_and(|arg| starts_with_spread(arg)))
    })
}

/// The `file:line` of each exact assertion on an owner call that spells its
/// arguments and its expected value. A test that spreads its arguments or
/// compares against a variable is left out (#22023).
fn ts_readable_exact_checks(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    let mut sites = Vec::new();
    // The candidates come ranked by how they reach the owner. The list names
    // only a few places, so the test files closest to the owner go first.
    let mut candidates: Vec<_> = candidates.iter().collect();
    candidates.sort_by_key(|candidate| {
        std::cmp::Reverse(super::related_tests::shared_directory_depth(
            &owner.file,
            &candidate.test.file,
        ))
    });
    for candidate in candidates {
        let test = candidate.test;
        if !candidate.relation.uses_oracle()
            || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        {
            continue;
        }
        let mut names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        let receivers =
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        // `import { f as real } from owner` beside `import { f } from other`:
        // the bare name is another function's. When it is the only way the test
        // has to the owner, it is the owner's, also through a re-export.
        if (names.len() > 1 || !receivers.is_empty())
            && owner_name_shadowed_by_unrelated_import(test, owner, alias_map, workspace_root)
        {
            names.retain(|name| *name != owner.name.as_str());
        }
        for assertion in &test.assertions {
            if assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                && ts_oracle_kind_matches_seam(&assertion.oracle_kind, &ProbeFamily::Predicate)
                && assertion.expected_value_or_variant.is_some()
                && ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)
                    .or_else(|| {
                        ts_generic_owner_call_arguments(
                            assertion.observed_expression.as_deref()?,
                            &names,
                            owner,
                            &receivers,
                        )
                    })
                    .is_some_and(|args| {
                        args.iter()
                            .all(|arg| super::local_boundary_operand::spells_its_value(arg))
                    })
            {
                let site = format!(
                    "{}:{}",
                    normalized_path(&test.file),
                    test.evidence_line(assertion)
                );
                if !sites.contains(&site) {
                    sites.push(site);
                }
            }
        }
    }
    sites
}

/// The arguments of the owner call `observed` is, whole, when it writes its
/// type arguments: `name<T>(...)` or `ns.owner<T>(...)`, optionally awaited.
fn ts_generic_owner_call_arguments(
    observed: &str,
    names: &[&str],
    owner: &TypeScriptOwner,
    receivers: &[String],
) -> Option<Vec<String>> {
    let observed = observed.trim();
    let observed = observed
        .strip_prefix("await ")
        .map_or(observed, str::trim_start);
    let qualified = receivers
        .iter()
        .filter_map(|receiver| observed.strip_prefix(receiver.as_str()))
        .filter_map(|rest| rest.trim_start().strip_prefix('.'))
        .map(|callee| (callee.trim_start(), owner.name.as_str()));
    names
        .iter()
        .map(|name| (observed, *name))
        .chain(qualified)
        .filter_map(|(callee, name)| generic_owner_argument_list(callee, name))
        .find(|rest| ts_is_one_argument_list(rest))
        .and_then(|rest| balanced_call_arguments(&rest[1..]))
        .map(positional_prefix)
}

/// Build the named limitation for a predicate whose boundary no strong
/// assertion reaches (RIPR-SPEC-0027 boundary witness).
pub(crate) fn ts_predicate_boundary_limitation(
    probe_shape: &TypeScriptProbeShape,
    line_text: &str,
    owner_name: &str,
) -> String {
    let boundary = if probe_shape.specific {
        typescript_boundary_discriminator(line_text)
    } else {
        None
    };
    match boundary {
        Some(boundary) if boundary.starts_with("typeof ") => format!(
            "Related tests reach `{owner_name}` with a strong oracle, but no strong assertion observes a `{owner_name}(...)` call whose argument is written as a value of the kind the changed test checks (`{boundary}`); a call that passes a value of another kind, or the kind's name as a string, does not discriminate the changed comparison."
        ),
        Some(boundary) => format!(
            "Related tests reach `{owner_name}` with a strong oracle, but no strong assertion observes a `{owner_name}(...)` call at the changed predicate boundary `{boundary}`; inputs on one side of the boundary do not discriminate the changed comparison."
        ),
        None if !probe_shape.specific => format!(
            "Related tests reach `{owner_name}` with a strong oracle, but the TypeScript preview adapter does not recognise the shape of the changed line, so static evidence cannot tie an assertion to it."
        ),
        None => format!(
            "Related tests reach `{owner_name}` with a strong oracle, but the changed line has no statically comparable predicate boundary; static evidence cannot tie an assertion to the changed branch."
        ),
    }
}

pub(crate) fn is_boundary_literal(operand: &str) -> bool {
    let operand = operand.trim();
    super::boundary_input::integer_literal(operand).is_some()
        || numeric_literal_value(operand).is_some()
        || matches!(operand, "true" | "false" | "null" | "undefined")
        || (operand.len() >= 2
            && ['"', '\'', '`']
                .iter()
                .any(|quote| operand.starts_with(*quote) && operand.ends_with(*quote)))
}

/// Canonical decimal text of a numeric literal token (`50`, `50.0`, `1_000`,
/// `10n`), or `None` when the token is not a plain decimal literal.
pub(crate) fn numeric_literal_value(token: &str) -> Option<String> {
    let token = token.trim().trim_end_matches('n').replace('_', "");
    if !token.starts_with(|ch: char| ch.is_ascii_digit())
        || !token.chars().all(|ch| ch.is_ascii_digit() || ch == '.')
        || token.matches('.').count() > 1
    {
        return None;
    }
    let (integer, fraction) = token.split_once('.').unwrap_or((token.as_str(), ""));
    let integer = match integer.trim_start_matches('0') {
        "" => "0",
        digits => digits,
    };
    let fraction = fraction.trim_end_matches('0');
    Some(if fraction.is_empty() {
        integer.to_string()
    } else {
        format!("{integer}.{fraction}")
    })
}

/// Matcher expected text that is a plain decimal, optionally with a leading
/// `+` or `-` (`-1`, `+1.5`). Nested or non-numeric unaries (`--1`, `-x`)
/// stay unparsed so they cannot borrow numeric liveness.
fn signed_numeric_expected_value(token: &str) -> Option<f64> {
    let token = token.trim();
    let (negative, rest) = if let Some(rest) = token.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = token.strip_prefix('+') {
        (false, rest)
    } else {
        (false, token)
    };
    let value = numeric_literal_value(rest)?.parse::<f64>().ok()?;
    Some(if negative { -value } else { value })
}

/// Return the argument lists (one per call) of every `<owner_name>(...)` call
/// inside `observed`, split at top-level commas.
/// Receiver names in `test` that bind to the owner's own module through a
/// namespace import (`import * as pricing from "../src/pricing"`). A member
/// call on such a receiver (`pricing.applyDiscount(...)`) IS an owner call,
/// while a same-named method on any other receiver (`other.total(...)`) is
/// not — this is the receiver resolution that keeps genuine namespace-import
/// witnesses credited without crediting unrelated receivers.
pub(crate) fn owner_namespace_receivers(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    let mut receivers: Vec<String> = test
        .imports_in_file
        .iter()
        .filter(|import| {
            import.namespace
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
        })
        .map(|import| import.local.clone())
        .collect();
    // RIPR-SPEC-0243 rule 5: a default import of a module whose `export
    // default { owner }` object holds the owner is the receiver of
    // `local.owner(...)`, exactly as a namespace import is.
    if owner.default_object_keys.contains(&owner.name) {
        receivers.extend(
            test.imports_in_file
                .iter()
                .filter(|import| {
                    super::related_tests::default_object_call_keys(import, test, owner)
                        .any(|key| key == owner.name)
                        && import_source_matches_owner(
                            import,
                            &test.file,
                            owner,
                            alias_map,
                            workspace_root,
                        )
                        && !super::related_tests::default_object_second_binding(
                            import,
                            test,
                            owner,
                            alias_map,
                            workspace_root,
                        )
                })
                .map(|import| import.local.clone()),
        );
    }
    // An ES namespace import of a barrel whose member named like the owner
    // is the owner's own export (#15923).
    for local in super::related_tests::barrel_namespace_receivers(test, owner) {
        if !receivers.contains(&local) {
            receivers.push(local);
        }
    }
    // A dynamic import binds the same module namespace a static
    // `import * as` would, but as a local declaration, so it never reaches
    // `imports_in_file`. Without it the member-call gate below would
    // silently no-op for `jest_dynamic_import_member_tobe` shapes
    // (RIPR-SPEC-0243 import_path_affinity; verdict corpus
    // `jest-spec0234-ex27`).
    for name in dynamic_import_namespace_bindings(&test.body_text) {
        let import = TypeScriptImport {
            source: name.source,
            imported: None,
            local: name.binding,
            namespace: true,
        };
        if !receivers.contains(&import.local)
            && import_source_matches_owner(&import, &test.file, owner, alias_map, workspace_root)
        {
            receivers.push(import.local);
        }
    }
    receivers
}

/// [`owner_namespace_receivers`] without a static namespace import the test
/// body rebinds (`const ns = { owner: () => ... }`): a call through that
/// local reaches the shadow, not the owner module. A dynamic-import binding
/// of the owner module is a body declaration by construction, so it stays
/// only as a [`sole_const_namespace_binding`]. A body holding a `\u`
/// escape can declare `ns` without spelling it (`const \u006es = ...`), so
/// it keeps no namespace receiver.
pub(crate) fn unshadowed_owner_namespace_receivers(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    if test.body_text.contains("\\u") {
        return Vec::new();
    }
    let dynamic: Vec<String> = dynamic_import_namespace_bindings(&test.body_text)
        .into_iter()
        .filter(|name| {
            let import = TypeScriptImport {
                source: name.source.clone(),
                imported: None,
                local: name.binding.clone(),
                namespace: true,
            };
            import_source_matches_owner(&import, &test.file, owner, alias_map, workspace_root)
        })
        .map(|name| name.binding)
        .filter(|name| sole_const_namespace_binding(&test.body_text, name))
        .collect();
    owner_namespace_receivers(test, owner, alias_map, workspace_root)
        .into_iter()
        .filter(|receiver| {
            dynamic.contains(receiver)
                || !local_identifier_declared_in_test_body(&test.body_text, receiver)
        })
        .collect()
}

/// `true` when the body binds `name` once, as `const name`, and uses it
/// otherwise only as a member receiver (`name.x`, `name?.x`). A `let` the
/// body reassigns, a second declaration, a parameter, a destructuring or
/// any bare use of the name leaves some occurrence not followed by `.`.
fn sole_const_namespace_binding(body_text: &str, name: &str) -> bool {
    let masked = ts_mask_keeping_byte_offsets(body_text);
    if masked.len() != body_text.len() || name.is_empty() {
        return false;
    }
    let part = |ch: Option<char>| {
        ch.is_some_and(|ch| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch))
    };
    let mut declarations = 0usize;
    for (at, _) in masked.match_indices(name) {
        let before = &masked[..at];
        let after = &masked[at + name.len()..];
        if part(before.chars().next_back()) || part(after.chars().next()) {
            continue;
        }
        let declares = before.trim_end().strip_suffix("const").is_some_and(|rest| {
            before.len() > before.trim_end().len() && !part(rest.chars().next_back())
        });
        if declares {
            declarations += 1;
        } else if !(after.starts_with('.') || after.starts_with("?.")) {
            return false;
        }
    }
    declarations == 1
}

/// A test-body dynamic import binding: the local name and the imported
/// module's literal source.
struct DynamicImportBinding {
    binding: String,
    source: String,
}

#[cfg(test)]
thread_local! {
    /// Bodies [`dynamic_import_namespace_bindings`] masked and scanned.
    pub(super) static DYNAMIC_IMPORT_BODY_READS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// `const|let|var <name> = [await] import("<module>")` bindings in a test
/// body. Located on the string/comment-masked body so text inside literals
/// cannot fabricate a binding; the module source is then read from the same
/// character range of the original body (the masker preserves character
/// offsets and keeps quote delimiters). Only a plain string-literal module
/// resolves: a non-literal `import()` argument stays an honest miss.
fn dynamic_import_namespace_bindings(body_text: &str) -> Vec<DynamicImportBinding> {
    fn is_ident_char(c: char) -> bool {
        crate::analysis::is_name_letter(c) || c == '_' || c == '$'
    }
    fn skip_spaces(chars: &[char], mut at: usize) -> usize {
        while at < chars.len() && chars[at].is_whitespace() {
            at += 1;
        }
        at
    }
    fn word_at(chars: &[char], at: usize, word: &str) -> bool {
        let n = word.chars().count();
        at + n <= chars.len()
            && chars[at..at + n].iter().collect::<String>() == word
            && chars.get(at + n).is_none_or(|c| !is_ident_char(*c))
    }
    // Every binding read below spells the `import` callee, and masking only
    // blanks text, so a body without the word has none. Most bodies do.
    if !body_text.contains("import") {
        return Vec::new();
    }
    #[cfg(test)]
    DYNAMIC_IMPORT_BODY_READS.with(|count| count.set(count.get() + 1));
    let masked = ts_mask_literals_and_comments(body_text);
    // The receiver extraction reads original characters at masked character
    // offsets; a length divergence would mean an offset-mismatched masker,
    // so refuse to guess.
    if masked.chars().count() != body_text.chars().count() {
        return Vec::new();
    }
    let original: Vec<char> = body_text.chars().collect();
    let masked_chars: Vec<char> = masked.chars().collect();
    let find_char = |haystack: &[char], needle: &str, from: usize| -> Option<usize> {
        let needle_chars: Vec<char> = needle.chars().collect();
        // A needle longer than the remaining haystack matches nowhere; the
        // saturating range below would still visit `from` and slice past the
        // end on a short body (e.g. `{}`), so refuse early.
        if from > haystack.len() || haystack.len() - from < needle_chars.len() {
            return None;
        }
        (from..=haystack.len() - needle_chars.len()).find(|&at| {
            haystack[at..at + needle_chars.len()]
                .iter()
                .collect::<String>()
                == needle
        })
    };
    let mut bindings = Vec::new();
    for keyword in ["const", "let", "var"] {
        let mut from = 0usize;
        while let Some(at) = find_char(&masked_chars, keyword, from) {
            from = at + keyword.len();
            let before_ok = at == 0 || !is_ident_char(masked_chars[at - 1]);
            if !before_ok {
                continue;
            }
            // Binding name: the identifier run after the keyword.
            let mut cursor = at + keyword.len();
            while cursor < masked_chars.len() && masked_chars[cursor].is_whitespace() {
                cursor += 1;
            }
            let name_start = cursor;
            while cursor < masked_chars.len() && is_ident_char(masked_chars[cursor]) {
                cursor += 1;
            }
            if cursor == name_start {
                continue;
            }
            let binding: String = masked_chars[name_start..cursor].iter().collect();
            // `=` (not `==`), then an optional `await`, then `import(`.
            while cursor < masked_chars.len() && masked_chars[cursor].is_whitespace() {
                cursor += 1;
            }
            if masked_chars.get(cursor) != Some(&'=') || masked_chars.get(cursor + 1) == Some(&'=')
            {
                continue;
            }
            cursor += 1;
            while cursor < masked_chars.len() && masked_chars[cursor].is_whitespace() {
                cursor += 1;
            }
            // Optional `await`, then the `import` callee.
            if word_at(&masked_chars, cursor, "await") {
                cursor += "await".len();
                cursor = skip_spaces(&masked_chars, cursor);
            }
            if !word_at(&masked_chars, cursor, "import") {
                continue;
            }
            cursor += "import".len();
            cursor = skip_spaces(&masked_chars, cursor);
            if masked_chars.get(cursor) != Some(&'(') {
                continue;
            }
            cursor += 1;
            while cursor < masked_chars.len() && masked_chars[cursor].is_whitespace() {
                cursor += 1;
            }
            // The masked argument must be a complete quoted literal whose
            // interior the masker blanked; anything else stays unresolved.
            let Some(&open) = masked_chars.get(cursor) else {
                continue;
            };
            if open != '"' && open != '\'' {
                continue;
            }
            let mut module = String::new();
            let mut closed = false;
            cursor += 1;
            while cursor < masked_chars.len() {
                let c = masked_chars[cursor];
                if c == open {
                    closed = true;
                    break;
                }
                // Interior is blanked by the masker; read the original.
                module.push(original.get(cursor).copied().unwrap_or(' '));
                cursor += 1;
            }
            if !closed {
                continue;
            }
            // The import must be the whole initializer: `)` then the end of
            // the statement. `import("m").then(() => fake())` binds the
            // callback's value, not the module namespace.
            cursor = skip_spaces(&masked_chars, cursor + 1);
            if masked_chars.get(cursor) != Some(&')') {
                continue;
            }
            let mut tail = cursor + 1;
            while tail < masked_chars.len()
                && masked_chars[tail].is_whitespace()
                && masked_chars[tail] != '\n'
            {
                tail += 1;
            }
            if !matches!(masked_chars.get(tail), None | Some(';' | '\n' | '\r' | '}')) {
                continue;
            }
            bindings.push(DynamicImportBinding {
                binding,
                source: module,
            });
        }
    }
    bindings
}

/// The trailing identifier segment immediately before the final `.` of
/// `before_match` — the receiver of a member call (`expect(pricing.` →
/// `pricing`). A receiver spelled after another member dot (`other. ns`)
/// is a member of that outer receiver, never a bare namespace receiver, so
/// this returns an empty string (which no receiver list contains). Anything
/// else before an optional gap (keywords like `await`, values, `?`/`!`
/// operators) leaves the receiver intact: only dots continue member access.
fn receiver_before_dot(before_match: &str) -> String {
    let trimmed = before_match.trim_end();
    let without_dot = trimmed.strip_suffix('.').unwrap_or(trimmed);
    let without_dot = without_dot.trim_end();
    let receiver: String = without_dot
        .chars()
        .rev()
        .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_' || *ch == '$')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if receiver.is_empty() {
        return receiver;
    }
    let head = without_dot.len() - receiver.len();
    match without_dot[..head]
        .chars()
        .rev()
        .find(|c: &char| !c.is_whitespace())
    {
        Some('.') => String::new(),
        _ => receiver,
    }
}

/// Return the argument lists (one per call) of every `<owner_name>(...)` call
/// inside `observed`, split at top-level commas.
///
/// A member match (`pricing.applyDiscount(...)`) is kept only when the
/// receiver is bound to the owner's own module via a namespace import
/// (`owner_receivers`); otherwise the match is a same-named method on an
/// unrelated receiver and is skipped. A test body that declares a local
/// binding of the owner name never reaches this function: the shadow guard
/// skips such a candidate entirely before calls are collected.
pub(crate) fn owner_call_arguments(
    observed: &str,
    owner_name: &str,
    owner_receivers: &[String],
) -> Vec<Vec<String>> {
    let mut calls = Vec::new();
    if owner_name.is_empty() {
        return calls;
    }
    for (idx, _) in observed.match_indices(owner_name) {
        // Skip matches embedded in a longer identifier (`otherShippingFee`):
        // the match must start at a real owner call.
        let Some(before) = observed.get(..idx) else {
            continue;
        };
        let preceded_by_identifier = before
            .chars()
            .next_back()
            .is_some_and(oxc_syntax::identifier::is_identifier_part);
        if preceded_by_identifier {
            continue;
        }
        // Member access (`receiver.owner(...)`): keep only when the receiver
        // resolves to the owner's own module (namespace import); a same-named
        // method on an unrelated receiver (`other.total(50)`) must not
        // witness the owner's boundary. Bare calls are filtered upstream by
        // the shadow guard, which skips a shadowing candidate entirely.
        if before.trim_end().ends_with('.')
            && !owner_receivers
                .iter()
                .any(|receiver| receiver == &receiver_before_dot(before))
        {
            continue;
        }
        let suffix = observed[idx + owner_name.len()..].trim_start();
        let Some(inner) = suffix.strip_prefix('(').or_else(|| {
            generic_owner_argument_list(&observed[idx..], owner_name)?.strip_prefix('(')
        }) else {
            continue;
        };
        if let Some(arguments) = balanced_call_arguments(inner) {
            calls.push(positional_prefix(arguments));
        }
    }
    calls
}

/// For an observed `owner<T>(...)`, read the argument list after the
/// parser-confirmed type arguments. A relational expression has no such list.
pub(super) fn generic_owner_argument_list<'a>(observed: &'a str, name: &str) -> Option<&'a str> {
    let observed = observed.trim();
    if !observed.strip_prefix(name)?.trim_start().starts_with('<') {
        return None;
    }
    let allocator = Allocator::default();
    let Expression::CallExpression(call) = Parser::new(&allocator, observed, SourceType::ts())
        .parse_expression()
        .ok()?
    else {
        return None;
    };
    if !matches!(&call.callee, Expression::Identifier(id) if id.name == name) {
        return None;
    }
    let types = call.type_arguments.as_ref()?;
    Some(observed.get(types.span.end as usize..)?.trim_start())
}

/// Parameter positions a spread call keeps marked unreadable.
const SPREAD_UNREADABLE_POSITIONS: usize = 16;

/// The call arguments with every position at or after the first spread
/// (`f(...xs, 5)`) replaced by the spread marker. A spread can supply any
/// number of values, so a later argument sits at an unknown position and a
/// parameter there is unreadable rather than absent: a reader that binds
/// arguments by index neither mistakes `5` for the next parameter nor reads
/// the missing value as `undefined` (#9645).
pub(crate) fn positional_prefix(mut arguments: Vec<String>) -> Vec<String> {
    let Some(at) = arguments
        .iter()
        .position(|argument| starts_with_spread(argument))
    else {
        return arguments;
    };
    arguments.truncate(at);
    // Each marker is distinct, so two unreadable positions never compare as
    // equal values (a boundary witness, #10476 review).
    // At least the spread's own position, so a spread past the fixed count
    // still reads as unreadable rather than absent.
    let end = SPREAD_UNREADABLE_POSITIONS.max(at + 1);
    arguments.extend((at..end).map(|position| format!("...#{position}")));
    arguments
}

/// `true` when the argument is a spread (`...xs`), also behind leading
/// comments: `f(/* items */ ...xs)` is still a spread.
fn starts_with_spread(argument: &str) -> bool {
    let mut rest = argument.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("/*") {
            let Some(end) = after.find("*/") else {
                return false;
            };
            rest = after[end + 2..].trim_start();
        } else if let Some(after) = rest.strip_prefix("//") {
            let Some(end) = after.find('\n') else {
                return false;
            };
            rest = after[end + 1..].trim_start();
        } else {
            return rest.starts_with("...");
        }
    }
}

/// Split the text after a call's opening parenthesis into its top-level
/// arguments, stopping at the matching closing parenthesis. Commas inside
/// strings, template literals, brackets, `/* */` or `//` comments and regex
/// literals do not split an argument; an unterminated comment, string or
/// regex leaves the list unreadable (`None`), so a caller that needs exact
/// arguments keeps its verdict instead of reading invented slots.
pub(crate) fn balanced_call_arguments(inner: &str) -> Option<Vec<String>> {
    use oxc_syntax::identifier::is_identifier_part;

    let chars: Vec<char> = inner.chars().collect();
    let mut closers = Vec::new();
    let mut quote: Option<char> = None;
    let mut template_start = 0;
    let mut tagged_template = false;
    let mut template_end = 0;
    let mut escaped = false;
    let mut block_comment = false;
    let mut line_comment = false;
    let mut regex = false;
    let mut regex_class = false;
    let mut skip_next = false;
    let mut previous = '\0';
    let mut last_significant = '\0';
    // The significant character before `last_significant`, so the second
    // `+` of `++` can see what preceded the first.
    let mut before_update = '\0';
    let mut bare_word_start = None;
    let mut current = String::new();
    let mut arguments = Vec::new();
    for (index, (byte, ch)) in inner.char_indices().enumerate() {
        if byte < template_end {
            continue;
        }
        if skip_next {
            // The second character of an opener has already been handled.
            current.push(ch);
            previous = '\0';
            skip_next = false;
            continue;
        }
        if block_comment {
            current.push(ch);
            if previous == '*' && ch == '/' {
                block_comment = false;
            }
            previous = ch;
            continue;
        }
        if line_comment {
            current.push(ch);
            if matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                line_comment = false;
            }
            previous = ch;
            continue;
        }
        if regex {
            current.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '[' {
                regex_class = true;
            } else if ch == ']' {
                regex_class = false;
            } else if ch == '/' && !regex_class {
                regex = false;
                last_significant = ')'; // The complete regex is an operand.
            } else if ch == '\n' {
                return None;
            }
            previous = ch;
            continue;
        }
        if let Some(open) = quote {
            current.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
                last_significant = open;
            } else if open == '`' && ch == '$' && chars.get(index + 1) == Some(&'{') {
                // Let the TypeScript grammar distinguish regexes, division and
                // nested templates inside the substitution.
                template_end = template_start
                    + interpolated_template_len(&inner[template_start..], tagged_template)?;
                current.push_str(&inner[byte + 1..template_end]);
                quote = None;
                last_significant = '`';
                previous = '`';
                continue;
            }
            previous = ch;
            continue;
        }
        match ch {
            '"' | '\'' | '`' => {
                if ch == '`' {
                    template_start = byte;
                    tagged_template = !regex_can_start(last_significant);
                }
                quote = Some(ch);
                current.push(ch);
            }
            '/' if chars.get(index + 1) == Some(&'/') => {
                line_comment = true;
                current.push(ch);
                continue;
            }
            '/' if chars.get(index + 1) == Some(&'*') => {
                block_comment = true;
                current.push(ch);
                // The opener's `*` is not the closer's: `/*/` opens a comment
                // that runs on, it does not close at the third character.
                skip_next = true;
                previous = '\0';
                continue;
            }
            '/' if regex_can_start(last_significant) && regex_end(&chars, index).is_some() => {
                regex = true;
                regex_class = false;
                current.push(ch);
            }
            '(' | '[' | '{' => {
                closers.push(match ch {
                    '(' => ')',
                    '[' => ']',
                    _ => '}',
                });
                current.push(ch);
            }
            ')' if closers.is_empty() => {
                let last = current.trim();
                if !last.is_empty() {
                    arguments.push(last.to_string());
                }
                return Some(
                    arguments
                        .into_iter()
                        .map(super::local_initializer::without_redundant_parentheses)
                        .collect(),
                );
            }
            ')' | ']' | '}' => {
                if closers.pop()? != ch {
                    return None;
                }
                current.push(ch);
            }
            ',' if closers.is_empty() => {
                arguments.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(ch),
        }
        if !ch.is_whitespace() {
            if is_identifier_part(ch) && !is_identifier_part(previous) {
                bare_word_start =
                    (!matches!(last_significant, '.' | '#')).then(|| current.len() - ch.len_utf8());
            }
            // A postfix `i++` / `i--` ends an operand, so a following `/`
            // divides: `f(i++ / 2, 3, j / 4)` has three arguments, not a
            // regex `/ 2, 3, j /` swallowing two commas (#14817 review).
            // Likewise a non-null assertion `x!` / `f()!` / `a[0]!` ends an
            // operand, so `i! / 2` divides.
            // A prefix `++/re/` keeps the regex: the update is postfix only
            // when an operand end precedes it.
            let postfix_update =
                matches!(ch, '+' | '-') && previous == ch && !regex_can_start(before_update);
            // `return!/re/` negates the regex; `obj.return!` asserts a property.
            let non_null = ch == '!'
                && (is_identifier_part(previous) || matches!(previous, ')' | ']'))
                && !regex_can_start(last_significant);
            let prefix_keyword = is_identifier_part(ch)
                && !chars
                    .get(index + 1)
                    .copied()
                    .is_some_and(is_identifier_part)
                && matches!(
                    bare_word_start.and_then(|at| current.get(at..)),
                    Some(
                        "return"
                            | "typeof"
                            | "throw"
                            | "void"
                            | "delete"
                            | "new"
                            | "case"
                            | "instanceof"
                            | "in"
                    )
                );
            before_update = last_significant;
            last_significant = if postfix_update || non_null {
                ')'
            } else if prefix_keyword {
                '('
            } else {
                ch
            };
        }
        previous = ch;
    }
    None
}

/// Find the first backtick that completes this template. A call reader receives
/// a source fragment that may continue past the call, so parse only candidate
/// prefixes. Cap retries on fragments containing many nested or stray backticks.
fn interpolated_template_len(source: &str, tagged: bool) -> Option<usize> {
    // The fragment has lost its enclosing function and source extension.
    // An async generator admits await and yield inside substitutions. A plain
    // function also permits those names as ordinary identifiers in scripts.
    let tag = if tagged { "tag" } else { "" };
    for (index, _) in source.match_indices('`').skip(1).take(32) {
        let end = index + 1;
        for function in ["async function*", "function"] {
            let expression = format!("{function}(){{return {tag}{}}}", &source[..end]);
            let expected_end = expression.len() - 1;
            if [SourceType::ts(), SourceType::tsx()]
                .into_iter()
                .any(|dialect| returned_template_end(&expression, dialect) == Some(expected_end))
            {
                return Some(end);
            }
        }
    }
    None
}

fn returned_template_end(expression: &str, dialect: SourceType) -> Option<usize> {
    let allocator = Allocator::default();
    let Expression::FunctionExpression(parsed) = Parser::new(&allocator, expression, dialect)
        .parse_expression()
        .ok()?
    else {
        return None;
    };
    let Statement::ReturnStatement(ret) = parsed.body.as_ref()?.statements.first()? else {
        return None;
    };
    let template = match ret.argument.as_ref()? {
        Expression::TemplateLiteral(template) => &**template,
        Expression::TaggedTemplateExpression(call) => &call.quasi,
        _ => return None,
    };
    Some(template.span.end as usize)
}

/// Whether a `/` after the last significant character can open a regex literal
/// rather than divide. After an operand end (identifier, number, string, `)`,
/// `]`, `}`) it is division, and whitespace does not change that, so `8 / 2`
/// stays division while `, /x/` opens a regex.
fn regex_can_start(last_significant: char) -> bool {
    !(oxc_syntax::identifier::is_identifier_part(last_significant)
        || matches!(last_significant, ')' | ']' | '}' | '\'' | '"' | '`'))
}

/// The index of the `/` that closes a regex literal starting at `start`, or
/// `None` when the text has no closing `/` before a line break (so the `/` is
/// division, not a regex).
fn regex_end(chars: &[char], start: usize) -> Option<usize> {
    let mut escaped = false;
    let mut class = false;
    for (offset, &ch) in chars.iter().enumerate().skip(start + 1) {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '[' {
            class = true;
        } else if ch == ']' {
            class = false;
        } else if ch == '/' && !class {
            return Some(offset);
        } else if ch == '\n' {
            return None;
        }
    }
    None
}

/// Both comparison operands must read the positions holding the equal values.
pub(crate) fn call_has_identical_arguments(
    arguments: &[String],
    params: &[String],
    left: &str,
    right: &str,
) -> bool {
    let read = |operand: &str| {
        params
            .iter()
            .position(|name| name == operand)
            .and_then(|position| arguments.get(position))
    };
    left != right
        && matches!((read(left), read(right)), (Some(a), Some(b)) if !a.is_empty() && a == b)
}

/// `true` when an object-literal argument binds both comparison operands
/// (matched by their last member segment, e.g. `props.amount` → `amount`) to
/// the same non-empty value text. Object arguments in dead positions (past
/// the owner's declared arity) are ignored (#4102 shape 1).
fn object_argument_pins_operands_equal(
    arguments: &[String],
    left: &str,
    right: &str,
    params: &[String],
) -> bool {
    let key_of = |operand: &str| operand.rsplit('.').next().unwrap_or(operand).to_string();
    let (left_key, right_key) = (key_of(left), key_of(right));
    if left_key.is_empty() || left_key == right_key {
        return false;
    }
    arguments.iter().enumerate().any(|(position, argument)| {
        let reads_field = |operand: &str| match operand.split_once('.') {
            Some((base, field)) => {
                params.get(position).is_some_and(|param| param == base)
                    && oxc_syntax::identifier::is_identifier_name(field)
            }
            None => params.is_empty() && is_bare_identifier(operand),
        };
        if !reads_field(left) || !reads_field(right) {
            return false;
        }
        matches!(
            (
                object_literal_field_value(argument, &left_key),
                object_literal_field_value(argument, &right_key),
            ),
            (Some(left_value), Some(right_value))
                if !left_value.is_empty() && left_value == right_value
        )
    })
}

/// owner's arity is known, and nothing is excluded when no parameter facts
/// exist (the remaining guards still apply).
enum ReadPosition {
    /// The comparison operand names the parameter at this index.
    Index(usize),
    /// The operand does not name a parameter, but the arity is known.
    Bounded(usize),
    /// No resolvable parameter facts — every position is plausible.
    Any,
    /// The operand is a derived local that is not an identity alias of one
    /// parameter (#15358): no argument position is known to feed it.
    Unknown,
}

fn comparison_read_position(operand: &str, owner: &TypeScriptOwner) -> ReadPosition {
    let segment = last_identifier_segment(operand);
    if let Some(idx) = owner.params.iter().position(|name| name == segment) {
        return ReadPosition::Index(idx);
    }
    // #15358: a bare derived local feeds from a parameter only when it is an
    // identity alias of exactly one (`const a = p;`, `const a = Math.abs(p);`).
    // Any other initializer (`Math.abs(p) / 2`, `-p`, `p + other`) can move
    // the value away from the argument, so no position is credited.
    // A bare name the owner's signature binds (a destructured or rest
    // parameter binding) keeps the legacy position reading; any other bare
    // name (a body local in any declaration form, a module or captured name)
    // is credited only as an identity alias. An owner with no recorded text
    // keeps the legacy reading.
    if is_bare_identifier(operand.trim())
        && owner.source_text.is_some()
        && !bound_in_signature(operand.trim(), owner)
    {
        return match identity_alias_parameter(operand.trim(), owner) {
            Some(idx) => ReadPosition::Index(idx),
            None => ReadPosition::Unknown,
        };
    }
    match owner.arity {
        Some(arity) => ReadPosition::Bounded(arity),
        None => ReadPosition::Any,
    }
}

/// The index of the owner parameter `name` is an identity alias of: a single
/// `const name = p;` or `const name = Math.abs(p);` (the argument is credited
/// only for a non-negative literal, which `Math.abs` leaves unchanged) in the
/// owner's own text, where `name` is bound nowhere else and the parameter is
/// never written.
fn identity_alias_parameter(name: &str, owner: &TypeScriptOwner) -> Option<usize> {
    let source = owner.source_text.as_deref()?;
    let mut initializer: Option<&str> = None;
    for line in source.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("const ")
            && let Some(after) = rest.trim_start().strip_prefix(name)
            && let Some(init) = declaration_initializer(after)
            && !after.starts_with(|ch: char| {
                crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'
            })
        {
            if initializer.is_some() {
                return None;
            }
            // The statement must end on this line: an initializer without a
            // `;` may continue onto the next line (`ms\n / 2`).
            initializer = Some(init.split_once(';').map(|(expr, _)| expr.trim())?);
        }
    }
    let initializer = initializer?;
    let abs_argument = initializer
        .strip_prefix("Math.abs(")
        .and_then(|rest| rest.strip_suffix(')'));
    // `Math` must be the builtin: any bare `Math` binding or parameter in
    // the owner (`const Math = scale;`) refuses the `Math.abs` reading.
    if abs_argument.is_some() && identifier_occurrences(source, "Math").next().is_some() {
        return None;
    }
    let parameter = abs_argument.unwrap_or(initializer).trim();
    let idx = owner.params.iter().position(|param| param == parameter)?;
    // Every occurrence of the alias name must be the one declaration or a
    // read, and the parameter must not be written.
    let declarations = identifier_occurrences(source, name)
        .filter(|(_, after)| declaration_initializer(after).is_some())
        .count();
    let parameter_written = identifier_occurrences(source, parameter).any(|(before, after)| {
        let after = after.trim_start();
        let assign = after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>");
        let compound = [
            "+=", "-=", "*=", "/=", "%=", "**=", "<<=", ">>=", ">>>=", "&=", "|=", "^=", "&&=",
            "||=", "??=", "++", "--",
            // A comment between the name and its operator hides the write
            // (`ms /* c */ = ms / 2`), so any comment there refuses.
            "/*", "//",
        ]
        .iter()
        .any(|op| after.starts_with(op));
        let prefixed = before.trim_end().ends_with("++") || before.trim_end().ends_with("--");
        // The signature's own `p = default` is an assignment-looking token
        // before the body opens; a default never rewrites the argument.
        let in_signature = before.rfind('{').is_none() && before.contains('(');
        // A loop or catch binding (`for (p of xs)`, `for (p in o)`,
        // `catch (p)`) or a redeclaration rebinds the name too.
        let head = before.trim_end();
        let rebound = after.starts_with("of ")
            || after.starts_with("in ")
            || ["let", "var", "const", "catch (", "catch("]
                .iter()
                .any(|keyword| head.ends_with(keyword));
        (assign && !in_signature)
            || compound
            || prefixed
            || rebound
            || (!in_signature && destructured(after))
    });
    // A nested function or arrow in the body may bind its own parameter of
    // the same name, so the alias may read that one instead (fail closed).
    let nested_function = source
        .find('{')
        .and_then(|open| source.get(open..))
        .is_some_and(|body| {
            body.contains("=>") || identifier_occurrences(body, "function").next().is_some()
        });
    (declarations == 1 && !parameter_written && !nested_function).then_some(idx)
}

/// `true` when `name` occurs in the owner's parameter list, so a bare operand
/// of that name is a parameter binding (`{ name }`, `{ name = 0 }`,
/// `...name`) rather than a body local (#15358 review).
fn bound_in_signature(name: &str, owner: &TypeScriptOwner) -> bool {
    let Some(source) = owner.source_text.as_deref() else {
        return false;
    };
    let end = signature_end(source);
    // A binding position only: after `{`, `,`, `(` or `...`, and before `}`,
    // `,`, `)` or a default `=`. A property key or type member
    // (`{ name: T }`), a rename target, a default expression (`= name`) or a
    // comment does not bind the name.
    source.get(..end).is_some_and(|signature| {
        identifier_occurrences(signature, name).any(|(before, after)| {
            let before = before.trim_end();
            let after = after.trim_start();
            let opens = before.ends_with('{')
                || before.ends_with(',')
                || before.ends_with('(')
                || before.ends_with("...");
            let closes = after.starts_with('}')
                || after.starts_with(',')
                || after.starts_with(')')
                || (after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>"));
            opens && closes
        })
    })
}

/// The byte offset where the owner's parameter list ends: the `)` matching
/// the first `(`, or the first `=>` when that comes earlier (a paren-less
/// arrow `x => ...`, or an arrow default that truncates the list, which only
/// loses credit). 0 when neither is found, so nothing reads as a parameter.
fn signature_end(source: &str) -> usize {
    let arrow = source.find("=>");
    let paren = source.find('(').and_then(|open| {
        let mut depth = 0usize;
        source
            .char_indices()
            .skip_while(|(at, _)| *at < open)
            .find_map(|(at, ch)| match ch {
                '(' => {
                    depth += 1;
                    None
                }
                ')' => {
                    depth = depth.saturating_sub(1);
                    (depth == 0).then_some(at + 1)
                }
                _ => None,
            })
    });
    match (arrow, paren) {
        (Some(arrow), Some(paren)) => arrow.min(paren),
        (Some(at), None) | (None, Some(at)) => at,
        (None, None) => 0,
    }
}

/// The initializer of a declaration whose binding name was just consumed:
/// `= init` or a typed `: <type> = init`. A type that holds `=>` (a function
/// type) or an `==`/`=>` operator is refused.
fn declaration_initializer(after: &str) -> Option<&str> {
    let after = after.trim_start();
    let rest = match after.strip_prefix(':') {
        Some(typed) => {
            let at = typed.find('=')?;
            if typed[..at].contains(['(', ')', '{', '}', '<', '>']) {
                return None;
            }
            &typed[at..]
        }
        None => after,
    };
    let init = rest.strip_prefix('=')?;
    (!init.starts_with(['=', '>'])).then_some(init)
}

/// `true` when the text after an identifier closes a destructuring pattern
/// that is then assigned (`({ ms } = o)`, `[ms] = arr`).
fn destructured(after: &str) -> bool {
    let mut depth = 0usize;
    for (at, ch) in after.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            '}' | ']' if depth == 0 => {
                let rest = after[at + 1..].trim_start();
                return rest.starts_with('=') && !rest.starts_with("==") && !rest.starts_with("=>");
            }
            '}' | ']' | ')' if depth > 0 => depth -= 1,
            ')' | ';' => return false,
            _ => {}
        }
    }
    false
}

/// `(text before, text after)` of each whole-word occurrence of `name`.
fn identifier_occurrences<'t>(
    text: &'t str,
    name: &'t str,
) -> impl Iterator<Item = (&'t str, &'t str)> + 't {
    text.match_indices(name).filter_map(move |(at, _)| {
        let before = &text[..at];
        let after = &text[at + name.len()..];
        let boundary = |ch: Option<char>| {
            !ch.is_some_and(|c| {
                crate::analysis::is_name_letter(c) || c == '_' || c == '$' || c == '.'
            })
        };
        (boundary(before.chars().next_back()) && boundary(after.chars().next()))
            .then_some((before, after))
    })
}

fn last_identifier_segment(operand: &str) -> &str {
    operand.trim().rsplit('.').next().unwrap_or(operand).trim()
}

/// `true` when the argument at the parameter a `typeof <param> == "<kind>"`
/// guard reads is written as a value of exactly that kind (#11196): a function
/// for `"function"`, a number literal for `"number"`. An input of another kind
/// cannot tell an edited kind apart, and the kind's name as a string literal
/// is a string input, not the kind it names. The parameter must be named by
/// the owner's own signature, and a type assertion on the argument does not
/// change the value it carries.
///
/// `equality_negation` (#12281): when the whole edit negates the guard's
/// equality operator, every input takes the other branch, so an argument
/// written with any statically readable kind (`42` against `"function"`)
/// witnesses the flip. An argument whose kind the text does not fix (an
/// identifier, a call) still credits nothing.
fn typeof_kind_input_reaches_read_argument(
    arguments: &[String],
    operand: &str,
    kind: &str,
    owner: &TypeScriptOwner,
    equality_negation: bool,
) -> bool {
    let kind = kind.trim().trim_matches(['"', '\'']);
    let Some(position) = owner
        .params
        .iter()
        .position(|param| param == operand.trim())
    else {
        return false;
    };
    arguments
        .get(position)
        .and_then(|argument| super::typeof_kind::literal_argument_typeof_kind(argument))
        .is_some_and(|argument_kind| equality_negation || argument_kind == kind)
}

/// `true` when the boundary literal reaches the argument position the changed
/// comparison reads (#4102 guards 1 and 2). The literal must stand alone as
/// the argument value — the whole argument tokenizes to the literal, or an
/// object-literal argument pins the comparison operand's field to it
/// (`{ total: 50 }` for `total >= 50`). Containment inside a larger
/// expression (`price + 100`) leaves the effective input unknown and never
/// credits, and an argument beyond the owner's readable positions
/// (`applyDiscount(150, 100)` against `applyDiscount(total)`) is never read.
fn boundary_literal_reaches_read_argument(
    arguments: &[String],
    literal: &str,
    left: &str,
    right: &str,
    owner: &TypeScriptOwner,
    strict_numeric_kind: bool,
    runs_past_loops: &dyn Fn() -> bool,
) -> bool {
    let operand = if is_boundary_literal(right) {
        left
    } else {
        right
    };
    if let Some((base, field)) = operand.split_once('.') {
        // #18978: a plain array literal pins its own element count.
        if field == "length" && array_argument_pins_length(owner, base, arguments, literal) {
            return true;
        }
        // A single static member can read an object pin at its base
        // parameter's position. A standalone scalar cannot pin that field.
        return oxc_syntax::identifier::is_identifier_name(field)
            && owner
                .params
                .iter()
                .position(|name| name == base)
                .and_then(|index| arguments.get(index))
                .is_some_and(|argument| {
                    object_argument_pins_literal(argument, field, literal, strict_numeric_kind)
                        || (field == "length"
                            && argument_pins_length(owner, base, argument, literal)
                            && runs_past_loops())
                });
    }
    if !can_read_positional_argument(operand, owner) {
        return false;
    }
    let position = comparison_read_position(operand, owner);
    let readable = |idx: usize| match position {
        ReadPosition::Index(read) => idx == read,
        ReadPosition::Bounded(arity) => idx < arity,
        ReadPosition::Any => true,
        ReadPosition::Unknown => false,
    };
    arguments.iter().enumerate().any(|(idx, argument)| {
        readable(idx)
            && (argument_stands_alone_as_literal(argument, literal, strict_numeric_kind)
                || object_argument_pins_literal(argument, operand, literal, strict_numeric_kind))
    })
}

/// A string built only from literals carries its JavaScript length in UTF-16
/// code units: a quoted literal, `'1'.repeat(100)`, a template or a `+` of
/// such strings, at the receiver's own position (#11137, #20342).
fn argument_pins_length(
    owner: &TypeScriptOwner,
    base: &str,
    argument: &str,
    literal: &str,
) -> bool {
    let value = argument.trim();
    if let Some(body) = value
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        return body.trim().is_empty() && numeric_literal_value(literal).as_deref() == Some("0");
    }
    super::boundary_input::integer_literal(literal)
        .and_then(|length| usize::try_from(length).ok())
        .is_some_and(|length| {
            super::string_argument::literal_string_value(value)
                .is_some_and(|value| value.encode_utf16().count() == length)
        })
        && owner.source_text.as_deref().is_some_and(|source| {
            // A later initializer can reassign an earlier parameter before
            // the body runs. A Unicode escape can hide a write from the
            // body scanner, which compares the spelling of each name.
            // For `str => ...` the first parentheses belong to the body.
            // The sole bare parameter cannot have a default initializer.
            let bare_arrow = owner.params.as_slice() == [base]
                && source
                    .split_once("=>")
                    .is_some_and(|(head, _)| head.trim() == base);
            !source.contains("\\u")
                && identifier_offsets(source, "arguments").is_empty()
                && identifier_offsets(source, "eval").is_empty()
                && (bare_arrow
                    || super::guard_entry_guard::parameter_defaults(source, &owner.params)
                        .is_some_and(|defaults| !defaults.contains(&true)))
                && ts_parameter_is_stable(source, base)
        })
}

/// `true` when `token` is a bigint spelling accepted by [`numeric_literal_value`]
/// (`4n`, `1_000n`): unsigned plain decimal digits with a trailing `n`.
fn numeric_literal_is_bigint(token: &str) -> bool {
    let token = token.trim();
    let digits = token.replace('_', "");
    digits.ends_with('n') && numeric_literal_value(token).is_some()
}

/// Sign and canonical decimal text for a numeric token (`-1`, `5n`, `-0`), or
/// `None` when the token is not a plain signed decimal / bigint literal.
/// `-0` and `0` normalize to the same sign so boundary credit treats them alike.
fn signed_canonical_decimal(token: &str) -> Option<(bool, String)> {
    let token = token.trim();
    let (mut negative, rest) = if let Some(rest) = token.strip_prefix('-') {
        (true, rest.trim())
    } else if let Some(rest) = token.strip_prefix('+') {
        (false, rest.trim())
    } else {
        (false, token)
    };
    let canonical = numeric_literal_value(rest)?;
    if canonical == "0" {
        negative = false;
    }
    Some((negative, canonical))
}

/// `true` when the canonical decimal values of two numeric literals match and,
/// when `strict_numeric_kind` is set, their bigint versus number kind matches
/// (`4` and `4n` must not match under strict equality).
fn numeric_literals_match_kind(argument: &str, literal: &str, strict_numeric_kind: bool) -> bool {
    let Some((expected_negative, expected)) = signed_canonical_decimal(literal) else {
        return false;
    };
    let Some((actual_negative, actual)) = signed_canonical_decimal(argument) else {
        return false;
    };
    if expected_negative != actual_negative || expected != actual {
        return false;
    }
    !strict_numeric_kind
        || numeric_literal_is_bigint(argument) == numeric_literal_is_bigint(literal)
}

fn comparison_requires_strict_numeric_kind(line_text: &str) -> bool {
    changed_comparison_operator(line_text)
        .is_some_and(|operator| operator == "===" || operator == "!==")
}

/// `true` when the whole argument is exactly the literal value: a plain
/// decimal (`50`, `50.0`, `1_000`, `50n`), the same quoted string, or the
/// bare token (`true` / `false` / `null` / `undefined` / an identifier
/// operand).
pub(crate) fn argument_stands_alone_as_literal(
    argument: &str,
    literal: &str,
    strict_numeric_kind: bool,
) -> bool {
    let argument = argument.trim();
    let literal = literal.trim();
    if super::boundary_input::integer_literal(literal).is_some()
        || numeric_literal_value(literal).is_some()
    {
        return numeric_literals_match_kind(argument, literal, strict_numeric_kind);
    }
    if let Some(body) = literal
        .strip_prefix(['"', '\'', '`'])
        .and_then(|rest| rest.strip_suffix(['"', '\'', '`']))
    {
        return ['"', '\'', '`'].iter().any(|quote| {
            argument.starts_with(*quote)
                && argument.ends_with(*quote)
                && argument.len() >= 2
                && argument.get(1..argument.len() - 1) == Some(body)
        });
    }
    argument == literal
}

/// `true` when an object-literal argument pins the comparison operand (matched
/// by its last identifier segment) to exactly the boundary literal —
/// `applyDiscount({ total: 50 })` for `total >= 50`. A same-value field
/// binding keeps the effective input known, unlike containment in a larger
/// expression.
fn object_argument_pins_literal(
    argument: &str,
    operand: &str,
    literal: &str,
    strict_numeric_kind: bool,
) -> bool {
    let key = last_identifier_segment(operand);
    if key.is_empty() {
        return false;
    }
    object_literal_field_value(argument, key)
        .is_some_and(|value| argument_stands_alone_as_literal(&value, literal, strict_numeric_kind))
}

/// The value text an object literal leaves in `key`, or `None` when the text
/// does not settle it. Members apply in source order: a later spread or
/// computed key can overwrite the field, and a later member of the same name
/// does. `{ ...defaults, total: 50 }` still pins `total`;
/// `{ total: 50, ...overrides }` does not.
pub(crate) fn object_literal_field_value(argument: &str, key: &str) -> Option<String> {
    let body = argument
        .trim()
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))?;
    let mut value = None;
    for member in balanced_call_arguments(&format!("{body})"))? {
        let member = member.trim();
        let (head, rest) = member.split_at(member.find([':', '(']).unwrap_or(member.len()));
        let name = head.trim();
        if name.trim_matches(['"', '\'']) == key
            && let Some(text) = rest.strip_prefix(':')
        {
            value = Some(text.trim().to_string());
        } else if name.contains("...")
            || name.contains(['[', '\\'])
            || !super::mock_payload_guard::identifier_offsets(name, key).is_empty()
        {
            // A spread, a computed or escaped key, a shorthand, a method, an
            // accessor or a commented key: the text names no plain value.
            value = None;
        }
    }
    value
}

/// `true` when this assertion's own matcher argument calls the owner
/// (`expect(applyDiscount(100)).toBe(applyDiscount(100))`): a self-comparing
/// tautology that can never discriminate the changed behavior (#4102
/// expected-side liveness). Only the assertion's own expected side counts
/// (#16458): a sibling assertion with the same observed text and an
/// owner-calling matcher does not veto this one.
fn expected_side_calls_owner(assertion: &TypeScriptAssertion, owner_name: &str) -> bool {
    // The tautology shape is the bare owner call; receiver resolution is
    // not needed to detect the expected side re-calling the owner.
    [
        assertion.dynamic_expected_text.as_deref(),
        assertion.expected_value_or_variant.as_deref(),
    ]
    .into_iter()
    .flatten()
    .any(|expected| {
        // A quoted expectation (`"format(100)"`) or a comment is not a call.
        let code = ts_mask_literals_and_comments(expected);
        !owner_call_arguments(&code, owner_name, &[]).is_empty()
    })
}

/// Byte offset of the matching close parenthesis within `inner` (which
/// excludes the opening paren), string-aware; `None` when unbalanced.
pub(super) fn balanced_close_offset(inner: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (offset, ch) in inner.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' => {
                if depth == 0 {
                    #[cfg(test)]
                    CLOSE_SEARCH_BYTES_READ.with(|bytes| bytes.set(bytes.get() + offset + 1));
                    return Some(offset);
                }
                depth -= 1;
            }
            ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    #[cfg(test)]
    CLOSE_SEARCH_BYTES_READ.with(|bytes| bytes.set(bytes.get() + inner.len()));
    None
}

#[cfg(test)]
thread_local! {
    /// Bytes this thread's [`balanced_close_offset`] searches have read: up
    /// to and including the close found, or the whole input when none is.
    pub(super) static CLOSE_SEARCH_BYTES_READ: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// Expected-side liveness for a witnessed boundary assertion (#4102).
///
/// Returns `Some(true)` when the expected literal equals exactly one of the
/// CHANGED and UNCHANGED behaviors' values at the boundary input, so the
/// assertion tells them apart (a test updated to the new value, or a test
/// still pinning the old value, which fails against the changed code);
/// `Some(false)` when it provably cannot (a dead test whose expectation is
/// wrong under both behaviors, or equal under both); `None` when the check is not
/// statically determinable (no owner body, unresolvable branches or bindings,
/// non-numeric expectation) — the witness decision then stands unchanged. The
/// one exception is a changed `if` statement whose branch pair this scan cannot
/// read (one-line, or nested in an arrow or `function`): that withholds
/// (`Some(false)`), because a pin that cannot be shown live must not stand.
///
/// The semantics are derived only from statically resolvable facts: the
/// changed comparison's operator, the observed argument values bound to the
/// comparison's parameters, and the two branch `return` expressions of the
/// changed `if` in the owner's own source. At the boundary input the changed
/// comparison takes the branch the new operator selects, and the unchanged
/// behavior took the opposite branch — that is exactly what makes the input
/// discriminating. Crate-visible so the typescript unit tests can pin the
/// `None` fail-closed contract directly.
#[cfg(test)]
pub(crate) fn expected_side_is_live(
    owner: &TypeScriptOwner,
    line_text: &str,
    left: &str,
    right: &str,
    arguments: &[String],
    expected: &str,
) -> Option<bool> {
    expected_side_is_live_at_source(
        owner, line_text, line_text, left, right, arguments, expected,
    )
}

fn expected_side_is_live_at_source(
    owner: &TypeScriptOwner,
    source_line: &str,
    boundary_text: &str,
    left: &str,
    right: &str,
    arguments: &[String],
    expected: &str,
) -> Option<bool> {
    let source = owner.source_text.as_deref()?;
    // An array literal is never a scalar branch value; it is judged below,
    // once the branches are known to be scalar-foldable.
    let expected_is_array = {
        let trimmed = expected.trim();
        (trimmed.starts_with('[') && trimmed.ends_with(']'))
            || (trimmed.starts_with('{') && trimmed.ends_with('}'))
    };
    let expected_value = if expected_is_array {
        None
    } else {
        Some(signed_numeric_expected_value(expected)?)
    };
    // The changed operator comes from the selected comparison identity; the
    // branch locator below reads the full source line (#10399).
    let operator = changed_comparison_operator(boundary_text)?;
    let lines: Vec<&str> = source.lines().collect();
    // Locate the changed line inside the owner body. Uniqueness runs before
    // the declared offset (#4117 review): a multiline variable declarator can
    // shift the offset onto a different line carrying identical predicate
    // text, so the branches are attributed only when exactly one line
    // matches; zero or duplicated matches skip the check instead of reading
    // the wrong branch pair.
    let mut matching = lines
        .iter()
        .enumerate()
        .filter(|(_, candidate)| candidate.trim() == source_line.trim())
        .map(|(index, _)| index);
    let start = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    // A one-line or nested changed `if` has no branch pair this scan can read.
    // The witness above already credited the pin, and a pair that cannot be
    // read cannot show the pin is live, so withhold rather than let a dead pin
    // stand (#10776). Only a plain `if` statement that opens a brace is held to
    // this: a changed ternary, `else if` or other expression keeps the previous
    // behavior.
    let head = lines[start].trim_start();
    // `else if` heads are left to the scan as before: their own closer sits on
    // the same line, so the net-brace test here does not describe them.
    let is_if_statement = ["if (", "if("].iter().any(|form| head.starts_with(form));
    // A brace-less `if (c) return 1;` (#10463) never reached the brace scan and
    // keeps its previous behavior, as does a condition that continues onto the
    // next line: only a line that opens a brace is read wrongly by the scan.
    if is_if_statement
        && head.contains('{')
        && changed_if_opens_its_own_body(&lines, start) != Some(true)
    {
        return Some(false);
    }
    let (true_expr, false_expr) = branch_return_expressions(&lines, start)?;
    let lhs = comparison_operand_value(left, owner, arguments)?;
    let rhs = comparison_operand_value(right, owner, arguments)?;
    let new_takes_true = comparison_holds(&operator, lhs, rhs)?;
    let bindings = observed_argument_bindings(owner, arguments);
    let (new_expr, old_expr) = if new_takes_true {
        (true_expr.as_str(), false_expr.as_str())
    } else {
        (false_expr.as_str(), true_expr.as_str())
    };
    let new_value = fold_numeric_expression(new_expr, &bindings)?;
    let old_value = fold_numeric_expression(old_expr, &bindings)?;
    // Both branches fold to numbers, so an array expectation equals neither:
    // the pin is dead on both versions and cannot show the change.
    let Some(expected_value) = expected_value else {
        return Some(false);
    };
    // Jest `toBe` uses `Object.is`, which distinguishes `+0` from `-0`.
    // Epsilon equality would credit `toBe(-0)` against a `return 0` branch.
    if expected_value == 0.0 || new_value == 0.0 || old_value == 0.0 {
        let matches_new = new_value.to_bits() == expected_value.to_bits();
        let matches_old = old_value.to_bits() == expected_value.to_bits();
        return Some(matches_new != matches_old);
    }
    let new_epsilon = 1e-9 * new_value.abs().max(1.0);
    let old_epsilon = 1e-9 * old_value.abs().max(1.0);
    let matches_new = (expected_value - new_value).abs() <= new_epsilon;
    let matches_old = (expected_value - old_value).abs() <= old_epsilon;
    // The expectation tells the two behaviors apart only when it equals
    // exactly one of them. A test pinning the pre-change value at the
    // boundary input fails against the changed code, so it notices the edit.
    Some(matches_new != matches_old)
}

/// The operator of the changed comparison, probed in the same ordered list
/// `typescript_boundary_discriminator` uses so the operands align.
fn changed_comparison_operator(line_text: &str) -> Option<String> {
    let expression = strip_typescript_control_prefix(line_text);
    COMPARISON_OPERATORS
        .into_iter()
        .find(|operator| expression.contains(operator))
        .map(str::to_string)
}

/// The numeric value a comparison operand evaluates to in the witnessed call:
/// the argument at that parameter's position when the operand names a
/// parameter, else the operand's own literal value.
fn comparison_operand_value(
    operand: &str,
    owner: &TypeScriptOwner,
    arguments: &[String],
) -> Option<f64> {
    let segment = last_identifier_segment(operand);
    if let Some(idx) = owner.params.iter().position(|name| name == segment)
        && let Some(value) = arguments
            .get(idx)
            .and_then(|argument| numeric_literal_value(argument))
            .and_then(|value| value.parse::<f64>().ok())
    {
        return Some(value);
    }
    numeric_literal_value(operand).and_then(|value| value.parse::<f64>().ok())
}

/// Parameter-name bindings for folding branch expressions: every parameter
/// whose observed argument position carries a plain numeric literal.
fn observed_argument_bindings(owner: &TypeScriptOwner, arguments: &[String]) -> Vec<(String, f64)> {
    owner
        .params
        .iter()
        .enumerate()
        .filter_map(|(idx, name)| {
            let value = arguments
                .get(idx)
                .and_then(|argument| numeric_literal_value(argument))
                .and_then(|value| value.parse::<f64>().ok())?;
            Some((name.clone(), value))
        })
        .collect()
}

/// The true/false-branch `return` expressions of the changed `if` at `start`
/// (0-based index into the owner source lines). Only two shapes are
/// attributed — a fall-through else-less branch and a plain `} else {` block;
/// nested branching, computed closers, quoted braces, and comments fail the
/// scan so the caller skips the check instead of attributing a wrong branch.
/// Fail closed (#4117 review): any top-level branch statement that is not
/// that branch's single `return` — notably a parameter reassignment, in
/// either branch or the fall-through — also fails the scan, because folding
/// the `return` expression with the original argument bindings would credit a
/// value the intervening statement already changed. Only closing braces at
/// the branch's own depth are recognized as branch closers.
pub(crate) fn branch_return_expressions(lines: &[&str], start: usize) -> Option<(String, String)> {
    if !changed_if_opens_its_own_body(lines, start)? {
        return None;
    }
    enum Phase {
        True,
        Else,
        Fallthrough,
        Done,
    }
    let mut phase = Phase::True;
    let mut depth: i64 = 1; // the changed line opened the if-body
    let mut true_return: Option<String> = None;
    let mut false_return: Option<String> = None;
    for text in lines.iter().skip(start + 1) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        if ["\"", "'", "`", "//", "/*"]
            .iter()
            .any(|marker| trimmed.contains(marker))
        {
            return None; // quoted braces or comments would corrupt the scan
        }
        match phase {
            Phase::Done => break,
            Phase::True => {
                if depth == 1 && trimmed.starts_with('}') {
                    if trimmed.contains("else") {
                        // `} else {`: the false branch body opens here.
                        if trimmed.contains("else if") || !trimmed.ends_with('{') {
                            return None;
                        }
                        phase = Phase::Else;
                        depth = 1;
                    } else if trimmed == "}" {
                        phase = Phase::Fallthrough;
                        depth = 0;
                    } else {
                        return None;
                    }
                    continue;
                }
                if depth == 1 {
                    if true_return.is_some() {
                        return None; // a statement follows the return: unattributable
                    }
                    true_return = Some(return_statement_expression(trimmed)?.to_string());
                }
                depth += trimmed.matches('{').count() as i64;
                depth -= trimmed.matches('}').count() as i64;
                if depth < 1 {
                    return None; // closed without a `}`-led line: unattributable
                }
            }
            Phase::Else => {
                if depth == 1 && trimmed.starts_with('}') {
                    if trimmed == "}" {
                        phase = Phase::Done;
                        continue;
                    }
                    return None;
                }
                if depth == 1 {
                    if false_return.is_some() {
                        return None; // a statement follows the return: unattributable
                    }
                    false_return = Some(return_statement_expression(trimmed)?.to_string());
                }
                depth += trimmed.matches('{').count() as i64;
                depth -= trimmed.matches('}').count() as i64;
                if depth < 1 {
                    return None;
                }
            }
            Phase::Fallthrough => {
                if trimmed.starts_with('}') {
                    break; // enclosing function body closed
                }
                if let Some(expression) = return_statement_expression(trimmed) {
                    false_return = Some(expression.to_string());
                    break;
                }
                // Fail closed (#4117 review): a statement before the
                // fall-through `return` (a parameter reassignment, another
                // branch) makes the folded value wrong — unattributable.
                return None;
            }
        }
    }
    match (true_return, false_return) {
        (Some(true_expr), Some(false_expr)) => Some((true_expr, false_expr)),
        _ => None,
    }
}

/// Whether the changed line at `start` leaves exactly one brace open (its own
/// if-body) and sits directly in the owner's body (#7433). The scan below
/// starts at depth 1, so a one-line `if (c) { return 1; }` would read the
/// enclosing block's next `return` as the true branch, and a changed `if`
/// inside a nested arrow or `function` would read that inner function's
/// returns instead of the owner's; an object-literal or class method counts as a
/// nested function too (#10776). Braces in strings and comments are blanked
/// first; `None` means the text could not be lined up, which also fails the scan.
fn changed_if_opens_its_own_body(lines: &[&str], start: usize) -> Option<bool> {
    lines.get(start)?;
    let masked = super::tests_extract::mask_comments_and_strings_text(&lines[..=start].join("\n"));
    let masked_lines: Vec<&str> = masked.split('\n').collect();
    if masked_lines.len() != start + 1 {
        return None;
    }
    let changed = masked_lines[start].trim();
    let net_open = changed.matches('{').count() as i64 - changed.matches('}').count() as i64;
    if !changed.ends_with('{') || net_open != 1 {
        return Some(false);
    }
    // One entry per brace still open before the changed line: whether that
    // brace opens a function body. The first entry is the owner's own body,
    // whatever it is declared with. A brace is a function body when the text
    // since the previous `{`, `}` or `;` ends with `=>` or names `function`, so
    // an ordinary block that merely shares its line with an arrow expression
    // stays an ordinary block.
    let mut opened_by_function: Vec<bool> = Vec::new();
    let mut segment = String::new();
    for line in &masked_lines[..start] {
        for c in line.chars().chain(std::iter::once('\n')) {
            match c {
                '{' => {
                    let names_function = segment
                        .split(|c: char| {
                            !(crate::analysis::is_name_letter(c) || c == '_' || c == '$')
                        })
                        .any(|token| token == "function");
                    opened_by_function.push(
                        segment.trim_end().ends_with("=>")
                            || names_function
                            || opens_method_body(&segment),
                    );
                    segment.clear();
                }
                '}' => {
                    opened_by_function.pop();
                    segment.clear();
                }
                ';' => segment.clear(),
                _ => segment.push(c),
            }
        }
    }
    Some(!opened_by_function.iter().skip(1).any(|nested| *nested))
}

/// Whether the text before a `{` is a method signature (`name(args)`,
/// `async name(args): T`, `static get name()`): a name, a parameter list that
/// closes before the brace, and an optional return type. Control heads
/// (`if (c)`, `for (...)`, `catch (e)`) have the same shape and are excluded by
/// keyword; a call that passes an object (`f(a, {`) never closes its list.
fn opens_method_body(segment: &str) -> bool {
    const MODIFIERS: [&str; 9] = [
        "public",
        "private",
        "protected",
        "static",
        "async",
        "get",
        "set",
        "readonly",
        "override",
    ];
    const NOT_A_NAME: [&str; 12] = [
        "if", "else", "for", "while", "switch", "catch", "with", "do", "return", "new", "function",
        "class",
    ];
    // A statement without a trailing `;` stays in `segment`, so the signature
    // is only the text after the last newline outside a parameter list
    // (`log(x)\nwhile (go) {` must not read `log(x)` as a method head).
    let mut depth = 0i64;
    let mut head_start = 0;
    let mut previous_head_start = 0;
    for (index, c) in segment.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            '\n' if depth == 0 => {
                previous_head_start = head_start;
                head_start = index + 1;
            }
            _ => {}
        }
    }
    if depth != 0 {
        return false;
    }
    // A brace on its own line (`pick(n)\n{`) leaves nothing after the last
    // newline, so the signature is the line before it.
    if segment[head_start..].trim().is_empty() {
        head_start = previous_head_start;
    }
    if !segment[head_start..].contains(')') {
        return false;
    }
    let mut rest = segment[head_start..]
        .trim_start()
        .trim_start_matches('*')
        .trim_start();
    loop {
        let word_end = rest
            .find(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
            .unwrap_or(rest.len());
        let word = &rest[..word_end];
        let after = rest[word_end..].trim_start();
        let another_name_follows = after.chars().next().is_some_and(|c| {
            crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '[' | '*')
        });
        if MODIFIERS.contains(&word) && another_name_follows {
            rest = after.trim_start_matches('*').trim_start();
            continue;
        }
        if word.is_empty() || NOT_A_NAME.contains(&word) {
            return false;
        }
        return signature_tail(after).is_some_and(|tail| tail.is_empty() || tail.starts_with(':'));
    }
}

/// The text after a method's optional `<...>` type-parameter list and its
/// balanced `(...)` parameter list, trimmed; `None` when `text` does not open
/// with them. `pick<T>(n)` is a head and a comparison like `f(s) < limit` has
/// trailing text that is not a return type.
fn signature_tail(text: &str) -> Option<&str> {
    let mut rest = text;
    if rest.starts_with('<') {
        let mut depth = 0i64;
        let mut previous = ' ';
        let mut end = None;
        for (index, c) in rest.char_indices() {
            match c {
                '<' => depth += 1,
                // `=>` inside a type argument is an arrow, not a closing bracket.
                '>' if previous != '=' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(index + 1);
                        break;
                    }
                }
                _ => {}
            }
            previous = c;
        }
        rest = rest[end?..].trim_start();
    }
    if !rest.starts_with('(') {
        return None;
    }
    let mut depth = 0i64;
    for (index, c) in rest.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(rest[index + 1..].trim());
                }
            }
            _ => {}
        }
    }
    None
}

/// The expression of a single-line `return <expr>;` statement, when `trimmed`
/// is exactly that shape.
fn return_statement_expression(trimmed: &str) -> Option<&str> {
    let expression = trimmed.strip_prefix("return ")?.strip_suffix(';')?.trim();
    (!expression.is_empty()).then_some(expression)
}

/// Evaluate the changed comparison at the bound operand values.
fn comparison_holds(operator: &str, lhs: f64, rhs: f64) -> Option<bool> {
    let epsilon = 1e-9 * lhs.abs().max(rhs.abs()).max(1.0);
    Some(match operator {
        "===" | "==" => (lhs - rhs).abs() <= epsilon,
        "!==" | "!=" => (lhs - rhs).abs() > epsilon,
        ">=" => lhs - rhs >= -epsilon,
        ">" => lhs - rhs > epsilon,
        "<=" => rhs - lhs >= -epsilon,
        "<" => rhs - lhs > epsilon,
        _ => return None,
    })
}

/// Constant-fold a numeric expression with `bindings` (identifier → value).
/// Supports decimal literals, bound identifiers, `+ - * / %`, unary minus,
/// and parentheses. Any other construct — unbound identifiers, calls, member
/// access, strings — fails the fold; the caller then skips the check rather
/// than approximating.
pub(crate) fn fold_numeric_expression(expression: &str, bindings: &[(String, f64)]) -> Option<f64> {
    let mut folder = Folder {
        chars: expression.chars().collect(),
        position: 0,
        bindings,
    };
    let value = folder.parse_expression()?;
    folder.skip_whitespace();
    if folder.position != folder.chars.len() {
        return None; // trailing tokens: not a pure numeric expression
    }
    Some(value)
}

struct Folder<'a> {
    chars: Vec<char>,
    position: usize,
    bindings: &'a [(String, f64)],
}

impl Folder<'_> {
    fn skip_whitespace(&mut self) {
        while self
            .chars
            .get(self.position)
            .is_some_and(|ch| ch.is_whitespace())
        {
            self.position += 1;
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.position).copied()
    }

    fn parse_expression(&mut self) -> Option<f64> {
        let mut left = self.parse_term()?;
        loop {
            self.skip_whitespace();
            match self.peek() {
                Some('+') => {
                    self.position += 1;
                    left += self.parse_term()?;
                }
                Some('-') => {
                    self.position += 1;
                    left -= self.parse_term()?;
                }
                _ => return Some(left),
            }
        }
    }

    fn parse_term(&mut self) -> Option<f64> {
        let mut left = self.parse_unary()?;
        loop {
            self.skip_whitespace();
            match self.peek() {
                Some('*') => {
                    self.position += 1;
                    left *= self.parse_unary()?;
                }
                Some('/') => {
                    self.position += 1;
                    let divisor = self.parse_unary()?;
                    if divisor == 0.0 {
                        return None;
                    }
                    left /= divisor;
                }
                Some('%') => {
                    self.position += 1;
                    let divisor = self.parse_unary()?;
                    if divisor == 0.0 {
                        return None;
                    }
                    left %= divisor;
                }
                _ => return Some(left),
            }
        }
    }

    fn parse_unary(&mut self) -> Option<f64> {
        self.skip_whitespace();
        match self.peek()? {
            '-' => {
                self.position += 1;
                Some(-self.parse_unary()?)
            }
            '+' => {
                self.position += 1;
                self.parse_unary()
            }
            '(' => {
                self.position += 1;
                let value = self.parse_expression()?;
                self.skip_whitespace();
                if self.peek() != Some(')') {
                    return None;
                }
                self.position += 1;
                Some(value)
            }
            ch if ch.is_ascii_digit() => self.parse_number(),
            ch if ch.is_alphabetic() || ch == '_' || ch == '$' => self.parse_binding(),
            _ => None,
        }
    }

    fn parse_number(&mut self) -> Option<f64> {
        let start = self.position;
        while self
            .chars
            .get(self.position)
            .is_some_and(|ch| ch.is_ascii_digit() || *ch == '.')
        {
            self.position += 1;
        }
        let text: String = self.chars[start..self.position].iter().collect();
        text.parse::<f64>().ok()
    }

    fn parse_binding(&mut self) -> Option<f64> {
        let start = self.position;
        while self
            .chars
            .get(self.position)
            .is_some_and(|ch| crate::analysis::is_name_letter(ch) || *ch == '_' || *ch == '$')
        {
            self.position += 1;
        }
        let name: String = self.chars[start..self.position].iter().collect();
        self.bindings
            .iter()
            .find(|(bound, _)| *bound == name)
            .map(|(_, value)| *value)
    }
}

// ── Family↔oracle-kind matching (RIPR-SPEC-0104) ─────────────────────────────

/// True when every oracle-eligible related test is registered under an
/// unevaluable `if` condition (#10438).
fn only_conditionally_registered_tests(candidates: &[TypeScriptRelatedCandidate<'_>]) -> bool {
    let mut eligible = candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .peekable();
    eligible.peek().is_some()
        && eligible.all(|candidate| candidate.test.conditional_registration.is_some())
}

/// True when every oracle-eligible related test holds assertion-like code the
/// extractor could not resolve, so the absence of a discriminator is unproven.
fn unresolved_assertions_only(
    candidates: &[TypeScriptRelatedCandidate<'_>],
    owner_name: &str,
) -> bool {
    let mut eligible = candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .peekable();
    eligible.peek().is_some()
        && eligible.all(|candidate| {
            candidate.test.assertions.is_empty()
                && candidate.test.assertion_admission == TypeScriptAssertionAdmission::Unresolved
                && body_asserts_in_unmodeled_callback(&candidate.test.body_text, owner_name)
        })
}

/// An `expect(` inside the argument span of a `.then(` or `forEach(async`
/// call that is tied to the owner: the owner is called in that span or in the
/// statement's receiver before the marker (`owner(x).then(...)`). These are
/// the two shapes RIPR-SPEC-0246 rule 2 refuses to collect although the
/// assertion still runs. Comments and string contents are blanked first, so a
/// marker in either never counts. An unrelated callback, and other
/// `Unresolved` causes (a shadowed `expect`, a no-op helper), stay actionable
/// gaps.
///
/// A third shape is a floating `expect(<owner call>).resolves|rejects...`
/// (#11535, RIPR-SPEC-0246 rule 4): jest-derived and conservative for vitest,
/// where an un-awaited, un-returned assertion may not fail the test. Known
/// over-demotions toward `static_unknown`: `expect.assertions(n)` tests, an
/// expression-bodied subtest, and a function-reference callback.
pub(super) fn body_asserts_in_unmodeled_callback(body: &str, owner_name: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    floating_promise_assertion_on_owner(&masked, owner_name)
        || body_asserts_in_then_callback(&masked, owner_name)
}

/// A floating `expect(<owner call>).resolves...` / `.rejects...` with no
/// `await` or `return` before it: the promise settles after the test body
/// ends, so the extractor withholds its credit (it cannot fail the test) and
/// the test reads `static_unknown` rather than an actionable gap, like the
/// `.then` shapes. `masked` has comments and strings blanked.
fn floating_promise_assertion_on_owner(masked: &str, owner_name: &str) -> bool {
    masked.match_indices("expect").any(|(at, _)| {
        // `expect(` or `expect.soft(`.
        let after = &masked[at + "expect".len()..];
        let callee_len = if after.starts_with('(') {
            "expect".len()
        } else if after.starts_with(".soft(") {
            "expect.soft".len()
        } else {
            return false;
        };
        if masked[..at]
            .chars()
            .next_back()
            .is_some_and(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.'))
        {
            return false;
        }
        // An awaited, returned or arrow-returned assertion is not floating.
        let before = masked[..at].trim_end();
        if before.ends_with("=>")
            || ["await", "return"].iter().any(|word| {
                before.strip_suffix(word).is_some_and(|rest| {
                    !rest.chars().next_back().is_some_and(|c| {
                        crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.')
                    })
                })
            })
        {
            return false;
        }
        let open = at + callee_len;
        let Some(close) = balanced_close_offset(&masked[open + 1..]).map(|c| open + 1 + c) else {
            return false;
        };
        let chain = masked[close + 1..].trim_start();
        // `expect(x).not.resolves...` keeps the async modifier after `.not`.
        let after_dot = chain.strip_prefix('.').map(str::trim_start);
        let async_chain = after_dot
            .map(|rest| {
                rest.strip_prefix("not")
                    .and_then(|tail| tail.trim_start().strip_prefix('.'))
                    .map_or(rest, str::trim_start)
            })
            .is_some_and(|rest| rest.starts_with("resolves") || rest.starts_with("rejects"));
        async_chain && text_calls_owner(&masked[open..=close], owner_name)
    })
}

fn body_asserts_in_then_callback(masked: &str, owner_name: &str) -> bool {
    let calls_owner = |text: &str| text_calls_owner(text, owner_name);
    [".then(", "forEach(async"].iter().any(|marker| {
        masked.match_indices(marker).any(|(start, _)| {
            let Some(offset) = marker.find('(') else {
                return false;
            };
            let open = start + offset;
            let mut depth = 0usize;
            let mut end = masked.len();
            for (i, byte) in masked.bytes().enumerate().skip(open) {
                match byte {
                    b'(' => depth += 1,
                    b')' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            end = i;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let tied_to_owner = calls_owner(&masked[receiver_start(masked, start)..start])
                || masked.get(open..end).is_some_and(calls_owner);
            tied_to_owner
                && masked.get(open..end).is_some_and(|span| {
                    // `assert.equal(...)` / `assert(...)` of `node:assert` reads
                    // like `expect(...)`: both still run when the runner
                    // reaches the callback (#9686).
                    ["expect(", "assert.", "assert("].iter().any(|call| {
                        span.match_indices(call).any(|(at, _)| {
                            !span[..at].chars().next_back().is_some_and(|c| {
                                crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.')
                            })
                        })
                    })
                })
        })
    })
}

/// Whether `text` calls `owner_name` directly or through an identifier
/// receiver chain (see [`body_asserts_in_unmodeled_callback`]).
fn text_calls_owner(text: &str, owner_name: &str) -> bool {
    text.match_indices(owner_name).any(|(at, _)| {
        let word = |c: char| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$');
        let mut before = text[..at].chars().rev().peekable();
        // A member call (`this.owner(`, `ns.owner(`, `a?.owner(`) ties the
        // same way a bare call does when its whole receiver is an
        // identifier chain; a call or index step anywhere in it
        // (`f().owner(`, `a[0].b.owner(`, `f().a.owner(`) is some other
        // receiver.
        let boundary = match before.next() {
            None => true,
            Some('.') => {
                before.next_if_eq(&'?');
                loop {
                    if before.next_if(|c| word(*c)).is_none() {
                        break false;
                    }
                    while before.next_if(|c| word(*c)).is_some() {}
                    match before.peek() {
                        Some('.') => {
                            before.next();
                            before.next_if_eq(&'?');
                        }
                        Some(')' | ']') => break false,
                        _ => break true,
                    }
                }
            }
            Some(c) => !word(c),
        };
        let after = &text[at + owner_name.len()..];
        boundary && (after.starts_with('(') || generic_call_args(after))
    })
}

/// Where the receiver of the `.then(` at `marker` begins: the start of its line
/// when code precedes the marker there, otherwise (the prettier layout, the
/// marker leading its own line) the start of the line holding the chain's head.
/// The walk back crosses only lines that continue a chain (they begin with `.`)
/// plus the one line that opens it, and stops at a `;` or a blank line, so an
/// earlier statement is never read as the receiver.
fn receiver_start(masked: &str, marker: usize) -> usize {
    let line_start = |at: usize| masked[..at].rfind('\n').map_or(0, |nl| nl + 1);
    let mut start = line_start(marker);
    // A line that begins with `.` continues a chain even when more steps
    // (`.catch(...).then(`) precede the marker on it.
    let continues = masked[start..marker].trim_start().starts_with('.');
    if !continues && !masked[start..marker].trim().is_empty() {
        return masked[..marker]
            .rfind(';')
            .map_or(start, |at| (at + 1).max(start));
    }
    while start > 0 {
        let previous = line_start(start - 1);
        let line = &masked[previous..start - 1];
        if line.trim().is_empty() || line.contains(';') {
            break;
        }
        start = previous;
        if !line.trim_start().starts_with('.') {
            break;
        }
    }
    start
}

/// `<...>(` after a callee name: a generic call, `owner<T>(x)`. The type
/// arguments are bounded to one line without parentheses, so `a < b` followed
/// by a call elsewhere is never read as one.
fn generic_call_args(after: &str) -> bool {
    if !after.starts_with('<') {
        return false;
    }
    let mut depth = 0usize;
    for (i, c) in after.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    return after[i + 1..].starts_with('(');
                }
            }
            '(' | ')' | ';' | '\n' | '{' | '}' => return false,
            _ => {}
        }
    }
    false
}

/// Blanks comment and string/template-literal contents, keeping byte length.
pub(super) fn mask_comments_and_strings(body: &str) -> String {
    let bytes = body.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0;
    while i < bytes.len() {
        let next = bytes.get(i + 1).copied();
        match bytes[i] {
            b'/' if next == Some(b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    out[i] = b' ';
                    i += 1;
                }
            }
            b'/' if next == Some(b'*') => {
                while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                    out[i] = b' ';
                    i += 1;
                }
                for slot in out.iter_mut().skip(i).take(2) {
                    *slot = b' ';
                }
                i += 2;
            }
            quote @ (b'"' | b'\'' | b'`') => {
                i += 1;
                while i < bytes.len() && bytes[i] != quote {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        out[i] = b' ';
                        i += 1;
                    }
                    out[i] = b' ';
                    i += 1;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    // Multi-byte characters inside masked spans become spaces byte by byte, so
    // the output stays valid UTF-8; fall back to the original on any surprise.
    String::from_utf8(out).unwrap_or_else(|_| body.to_string())
}

/// Returns `true` when `oracle_kind` can observe the seam identified by
/// `probe_family` (RIPR-SPEC-0104). The mapping table lives in
/// [`crate::domain::ts_oracle_kind_matches_seam`].
pub(crate) use crate::domain::ts_oracle_kind_matches_seam;

/// A raw exact assertion is still present when the bounded push witness
/// withdraws its change-specific credit. Only an eligible owner path may
/// supply that fact to the confidence explanation.
pub(crate) fn ts_push_raw_eligible(
    candidates: &[TypeScriptRelatedCandidate<'_>],
    push_facts: &super::push_argument_guard::PushArgumentFacts,
    family: &ProbeFamily,
) -> bool {
    let related = || {
        candidates.iter().filter(|candidate| {
            candidate.relation.uses_oracle() && candidate_observes_owner_call(candidate)
        })
    };
    // Another test can see the change through a check that ripr does not read
    // as exact. The sentence about the mock check would then be untrue.
    let all_blind = related().all(|candidate| push_facts.is_blind(candidate.test));
    related().any(|candidate| {
        candidate.test.assertions.iter().any(|assertion| {
            push_facts.withhold(candidate.test, assertion)
                && (assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                    || all_blind && assertion.mock_payload.is_some())
                && ts_oracle_kind_matches_seam(&assertion.oracle_kind, family)
        })
    })
}

/// The owner and the import context its test-side aliases are read in
/// (#19528).
#[derive(Clone, Copy)]
pub(crate) struct OwnerImportScope<'a> {
    pub(crate) owner: &'a TypeScriptOwner,
    pub(crate) alias_map: Option<&'a TsAliasMap>,
    pub(crate) workspace_root: Option<&'a Path>,
}

/// Compute the strongest oracle kind and strength that MATCHES the changed
/// seam's probe family, by iterating assertions at the assertion level across
/// oracle-eligible candidates (RIPR-SPEC-0104).
///
/// This is the family-aware replacement for the former per-test max over
/// `related: Vec<RelatedTest>` (which collapsed each test to one
/// `oracle_kind` via `strongest_assertion`). The collapsed kind may be
/// wrong-family (e.g., a test with both `.toThrow(DiscountError)` and
/// `.toBeGreaterThan(0)` collapses to `ExactErrorVariant` / Strong — but
/// `ExactErrorVariant` does NOT match a `ReturnValue` seam).
///
/// By filtering at the assertion level before taking the max, a multi-assertion
/// test can still contribute its family-matching assertion even when its
/// overall-strongest assertion is wrong-family — the anti-over-correction
/// invariant (RIPR-SPEC-0104 control 4).
///
/// Returns `(rank: u8, kind: OracleKind)` where rank is the
/// `oracle_strength.rank()` of the best matching assertion, and kind is its
/// `oracle_kind`. Returns `(0, OracleKind::Unknown)` when there are no
/// candidates observing an owner call or no family-matching assertion.
///
/// Candidates qualify via `candidate_observes_owner_call`: trusted relations
/// by construction, and gate-denied relations whose test still contains an
/// owner-name call. Oracle classification is independent of relation credit —
/// the exposure decision separately consumes `has_oracle_eligible_relation`,
/// so a heuristic-only relation can never promote here.
pub(crate) fn strongest_family_matching_oracle(
    probe_family: &ProbeFamily,
    scope: OwnerImportScope<'_>,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    error_facts: &ErrorChangeFacts,
    mock_facts: &MockCallFacts,
    pin_facts: &PinFacts,
    push_facts: &super::push_argument_guard::PushArgumentFacts,
) -> (u8, OracleKind) {
    let mut best_rank: u8 = 0;
    let mut best_kind = OracleKind::Unknown;
    // RIPR-SPEC-0247 rule 1 reads only effect families; a value seam still
    // excludes `mock_expectation` below.
    let effect_family = matches!(
        probe_family,
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion
    );

    for candidate in candidates {
        if !candidate_observes_owner_call(candidate) {
            continue;
        }
        let owner_name = scope.owner.name.as_str();
        // #19528: the payload guard reads the owner's import aliases in
        // this test whatever relation won, so a direct call elsewhere in
        // the test does not hide `parseHeader(...)` in the payload.
        // A named import binds a module export, never a class method.
        let owner_alias_owned = if matches!(
            scope.owner.owner_kind,
            OwnerKind::Method | OwnerKind::ClassMethod
        ) {
            Vec::new()
        } else {
            let mut aliases: Vec<String> = import_alias_owner_locals(
                candidate.test,
                scope.owner,
                scope.alias_map,
                scope.workspace_root,
            )
            .into_iter()
            .map(str::to_string)
            .collect();
            aliases.extend(owner_namespace_receivers(
                candidate.test,
                scope.owner,
                scope.alias_map,
                scope.workspace_root,
            ));
            aliases
        };
        let owner_aliases: Vec<&str> = owner_alias_owned.iter().map(String::as_str).collect();
        let mock_counts =
            if matches!(probe_family, ProbeFamily::SideEffect) && !mock_facts.line_added() {
                mock_call_count_assertions(candidate.test)
            } else {
                Vec::new()
            };
        for (assertion_index, assertion) in candidate.test.assertions.iter().enumerate() {
            let (kind, strength) = match (&assertion.error_payload, &assertion.mock_payload) {
                _ if push_facts.withhold(candidate.test, assertion) => {
                    let kind = match assertion.oracle_kind {
                        OracleKind::MockExpectation => OracleKind::MockExpectation,
                        _ => OracleKind::ExactValue,
                    };
                    (kind, OracleStrength::Weak)
                }
                // #22675: `app.close()` rejecting says nothing about an error
                // in `app.setLimit`, also when the test runs both.
                _ if matches!(assertion.oracle_kind, OracleKind::ExactErrorVariant)
                    && !error_facts.handed_out.is_empty()
                    && !super::enclosing_member::checks_all(
                        candidate.test,
                        assertion,
                        &error_facts.handed_out,
                    ) =>
                {
                    (OracleKind::BroadError, OracleStrength::Weak)
                }
                // #18988: the edited predicate can be on a different line
                // from the throw. A verified boundary call pins whether
                // that class is thrown, even when no payload was edited.
                (Some(_), _)
                    if matches!(probe_family, ProbeFamily::Predicate)
                        && pin_facts.credits(&candidate.test.file, assertion)
                        && payload_call_may_reach_owner(
                            &candidate.test.body_text,
                            assertion.observed_expression.as_deref(),
                            owner_name,
                            &owner_aliases,
                        ) =>
                {
                    (OracleKind::ExactValue, OracleStrength::Strong)
                }
                // #18869: a payload whose thrown callback runs another
                // function says nothing about the owner's error, even when
                // another assertion of the test relates it to the owner.
                (Some(payload), _)
                    if matches!(assertion.oracle_kind, OracleKind::ExactErrorVariant)
                        && (!error_payload_credits(payload, error_facts)
                            || (matched_object_misses_edit(payload, error_facts)
                                && payload_is_owner_call(
                                    &candidate.test.body_text,
                                    assertion.observed_expression.as_deref(),
                                    owner_name,
                                    &owner_aliases,
                                ))
                            || !payload_call_may_reach_owner(
                                &candidate.test.body_text,
                                assertion.observed_expression.as_deref(),
                                owner_name,
                                &owner_aliases,
                            )) =>
                {
                    (OracleKind::BroadError, OracleStrength::Weak)
                }
                // #7315 under the #6798 verdict owner: a literal rejection
                // equality promoted to `exact_error_variant` carries its
                // pinned reason in `expected_value_or_variant` while
                // `error_payload` stays `None`. A reason the changed line
                // never throws observes a different throw site, so it reads
                // `broad_error` / weak for this change.
                (None, _)
                    if matches!(assertion.oracle_kind, OracleKind::ExactErrorVariant)
                        && !literal_rejection_credits(
                            assertion.expected_value_or_variant.as_deref(),
                            error_facts,
                        ) =>
                {
                    (OracleKind::BroadError, OracleStrength::Weak)
                }
                (_, Some(payload))
                    if effect_family
                        && matches!(assertion.oracle_kind, OracleKind::MockExpectation)
                        && mock_facts.credits_in_test(payload, candidate.test) =>
                {
                    (OracleKind::MockExpectation, OracleStrength::Strong)
                }
                // RIPR-SPEC-0243 decision 22: a call count does not see the
                // arguments a changed side-effect call sends. An added call
                // changes the count, so it keeps the exact reading.
                _ if matches!(probe_family, ProbeFamily::SideEffect)
                    && !mock_facts.line_added()
                    && mock_counts.get(assertion_index).copied().unwrap_or(false) =>
                {
                    (OracleKind::MockExpectation, OracleStrength::Weak)
                }
                // RIPR-SPEC-0249 rule 1: a class pin on a predicate whose
                // branches return different classes.
                _ if pin_facts.credits(&candidate.test.file, assertion) => {
                    (OracleKind::ExactValue, OracleStrength::Strong)
                }
                _ => (
                    assertion.oracle_kind.clone(),
                    assertion.oracle_strength.clone(),
                ),
            };
            if !ts_oracle_kind_matches_seam(&kind, probe_family) {
                continue;
            }
            let rank = strength.rank();
            if rank > best_rank {
                best_rank = rank;
                best_kind = kind;
            }
        }
    }

    (best_rank, best_kind)
}

/// RIPR-SPEC-0247 rule 1: a related row whose test holds a credited mock
/// payload shows that assertion at its change-specific `mock_expectation` /
/// strong reading, so the public row agrees with the verdict it supports.
/// Keep the credited assertion in the evidence as well as the public row.
pub(super) fn project_credited_mock_rows(
    related: &mut [RelatedTest],
    evidence: &mut [row_evidence::RowEvidence<'_>],
    mock_facts: &MockCallFacts,
) {
    for (row, record) in related.iter_mut().zip(evidence) {
        let candidate = record.candidate;
        if !candidate_observes_owner_call(&candidate)
            || row.oracle_strength.rank() >= OracleStrength::Strong.rank()
        {
            continue;
        }
        let credited = candidate.test.assertions.iter().find(|assertion| {
            matches!(assertion.oracle_kind, OracleKind::MockExpectation)
                && assertion
                    .mock_payload
                    .as_ref()
                    .is_some_and(|payload| mock_facts.credits_in_test(payload, candidate.test))
        });
        if let Some(assertion) = credited {
            record.project_credit(row, assertion, OracleKind::MockExpectation);
        }
    }
}

/// RIPR-SPEC-0249 rule 1: a related row whose test holds a credited
/// `toBeInstanceOf` pin shows it at its `exact_value` / strong reading, so
/// the public row agrees with the verdict it supports.
fn project_credited_pin_rows(
    related: &mut [RelatedTest],
    evidence: &mut [row_evidence::RowEvidence<'_>],
    pin_facts: &PinFacts,
) {
    for (row, record) in related.iter_mut().zip(evidence) {
        let candidate = record.candidate;
        if row.oracle_strength.rank() >= OracleStrength::Strong.rank() {
            continue;
        }
        let credited = candidate
            .test
            .assertions
            .iter()
            .find(|assertion| pin_facts.credits(&candidate.test.file, assertion));
        if let Some(assertion) = credited {
            record.project_credit(row, assertion, OracleKind::ExactValue);
        }
    }
}

/// `true` when `assertion` observes the whole result of one owner call:
/// `owner(...)` or `ns.owner(...)`, optionally awaited, or a local bound
/// once to that call. `owner(...).field` and `f(owner(...))` do not.
pub(crate) fn ts_observes_whole_owner_result(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    owner: &TypeScriptOwner,
    receivers: &[String],
) -> bool {
    let Some(observed) = assertion.observed_expression.as_deref() else {
        return false;
    };
    let observed = observed.trim();
    let observed = observed
        .strip_prefix("await ")
        .map_or(observed, str::trim_start);
    ts_is_bare_owner_call(observed, owner, receivers)
        || ts_observed_local_owner_call_arguments(test, assertion, &owner.name, receivers).is_some()
}

/// `true` when `observed` is exactly one call `owner(...)` or
/// `ns.owner(...)` for a receiver `ns`.
fn ts_is_bare_owner_call(observed: &str, owner: &TypeScriptOwner, receivers: &[String]) -> bool {
    std::iter::once(String::new())
        .chain(receivers.iter().map(|receiver| format!("{receiver}.")))
        .any(|prefix| {
            observed
                .strip_prefix(prefix.as_str())
                .and_then(|rest| rest.strip_prefix(owner.name.as_str()))
                .is_some_and(ts_is_one_argument_list)
        })
}

/// RIPR-SPEC-0249 rule 1 / RIPR-SPEC-0250 rule 1 (amended 2026-10-15):
/// [`ts_observes_whole_owner_result`], or a pin on `f(owner(...))` where
/// `f` is a test-local identity helper of the test file
/// (`TypeScriptTest::identity_helpers_in_file`) and its one argument is the
/// owner call itself (`owner(...)` or `ns.owner(...)`, not awaited, not a
/// local, a member or a second argument). `f` returns its argument, so the
/// pin observes the same value as `expect(owner(...))`.
pub(crate) fn ts_observes_whole_owner_result_through_identity(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    owner: &TypeScriptOwner,
    receivers: &[String],
) -> bool {
    ts_observes_whole_owner_result(test, assertion, owner, receivers)
        || ts_observes_identity_wrapped_owner_call(test, assertion, owner, receivers)
}

fn ts_observes_identity_wrapped_owner_call(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    owner: &TypeScriptOwner,
    receivers: &[String],
) -> bool {
    let Some(observed) = assertion.observed_expression.as_deref() else {
        return false;
    };
    let observed = observed.trim();
    let observed = observed
        .strip_prefix("await ")
        .map_or(observed, str::trim_start);
    test.identity_helpers_in_file.iter().any(|helper| {
        observed
            .strip_prefix(helper.as_str())
            .filter(|rest| ts_is_one_argument_list(rest))
            .and_then(|rest| rest.get(1..rest.len() - 1))
            .is_some_and(|inner| ts_is_bare_owner_call(inner.trim(), owner, receivers))
    })
}

/// Classify a changed TypeScript/JavaScript line and return a finding.
///
/// `workspace_root` enforces package-local ownership when `Some`: a test in
/// `packages/b/` will not be selected as an owner relation for a source file in
/// `packages/a/`.  Pass `None` to preserve the previous single-package
/// behaviour (used in unit tests).
///
/// `reexport_index` enables bounded re-export tracing for test discovery.
/// Pass `&ReExportIndex::empty()` to disable (backward-compatible for unit tests).
// 8 parameters — all are structurally distinct context tokens required by the
// TypeScript classifier pipeline; bundling them would force a heap allocation
// per call.  The count is stable; no further parameters are planned.
/// Test-only convenience over [`classify_change_with_alias_state`] for the
/// 65 unit-test call sites that do not exercise the alias-load gap
/// (#4106-B); production always threads the typed gap through the extended
/// entry point.
#[cfg(test)]
#[allow(
    clippy::too_many_arguments,
    reason = "8 structurally-distinct context tokens; bundling forces heap allocation; count is stable"
)]
pub(crate) fn classify_change(
    file: &Path,
    line: usize,
    line_text: &str,
    owners: &[TypeScriptOwner],
    all_tests: &[TypeScriptTest],
    workspace_root: Option<&Path>,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
) -> Option<Finding> {
    classify_change_with_alias_state(
        file,
        line,
        line_text,
        None,
        owners,
        all_tests,
        workspace_root,
        reexport_index,
        alias_map,
        None,
    )
}

/// Like [`classify_change`], but carries the typed flag-ON alias-map load gap
/// (#4106-B) so the `typescript_path_alias_unresolved` advice names the real
/// fail-closed cause (missing / unparseable / `extends` / unreadable
/// config) instead of telling the user to enable a flag that is already on.
///
/// This entry point owns the owner lookup: it runs once per changed line in
/// the live driver, so the file comparison must stay allocation-free
/// (#10021 — `normalized_path` allocated a String per workspace owner per
/// changed line, which made large diffs in owner-heavy files quadratic: 10k
/// edited lines in a 100k-owner file cost ~136 s over baseline). The
/// component-wise Path compare covers the common same-spelling case; the
/// normalizing compare remains the fallback for divergent spellings (`\`
/// vs `/`, a leading `./`). The hot per-line driver instead resolves the
/// owner against a per-file index and calls [`classify_resolved_owner`].
#[cfg(test)]
#[allow(
    clippy::too_many_arguments,
    reason = "10 structurally-distinct context tokens; bundling forces heap allocation; count is stable"
)]
pub(crate) fn classify_change_with_alias_state(
    file: &Path,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owners: &[TypeScriptOwner],
    all_tests: &[TypeScriptTest],
    workspace_root: Option<&Path>,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    alias_unavailable: Option<&TsAliasMapLoadGap>,
) -> Option<Finding> {
    let changed_file = normalized_path(file);
    let owner = owners
        .iter()
        .filter(|owner| {
            owner.file.as_path() == file || normalized_path(&owner.file) == changed_file
        })
        .find(|owner| line >= owner.start_line && line <= owner.end_line)?;
    let relation_index = RelationIndex::empty();
    let context = owner_line_context(
        owner,
        all_tests,
        workspace_root,
        reexport_index,
        &relation_index,
        alias_map,
    );
    classify_resolved_owner(
        file,
        line,
        line_text,
        old_line_text,
        owner,
        owners,
        &context,
        all_tests,
        None,
        workspace_root,
        reexport_index,
        alias_map,
        alias_unavailable,
        None,
    )
}

/// Per-owner memoization of the four workspace-wide `all_tests` scans the
/// changed-line classifier performs for an owner (#10021): related test
/// candidates, related mock paths, and the two named-limitation scans. The
/// scans depend on the owner and the workspace state, never on the changed
/// line, so a per-file driver that classifies many lines of the same owner
/// computes them once instead of once per line. In a test-heavy workspace
/// (thousands of test files) each scan was ~0.15 s per call, so an owner
/// with many changed lines paid a multiplicative cost per line.
pub(crate) struct OwnerLineContext<'a> {
    pub(crate) related_candidates: Vec<TypeScriptRelatedCandidate<'a>>,
    /// More than one line of the owner changed.
    pub(crate) several_owner_lines_changed: bool,
    pub(crate) mock_paths: Vec<String>,
    pub(crate) named_limitations_from_ownership: Vec<TypeScriptNamedLimitation>,
    pub(crate) named_limitations_from_spy: Vec<TypeScriptNamedLimitation>,
    pub(super) added_guard: Option<std::sync::Arc<added_guard::Guard>>,
    /// Whole-file one-for-one replacement established by the diff-owning driver.
    /// A per-line old counterpart alone cannot rule out other removed calls.
    pub(crate) single_line_replacement: bool,
    /// The owner's module before and after the edit, when both can be read.
    pub(crate) versions: Option<super::result_reach::Versions>,
    /// What `versions` can return for the calls the tests assert, read once.
    pub(crate) result_reading: std::sync::OnceLock<super::result_reach::Reading>,
    /// The line under classification is this deleted one, by its number in
    /// the old module. Set per line by the diff-owning driver.
    pub(crate) deleted_line: Option<usize>,
    /// One aligned replacement in the owner. Other owners can have their
    /// own aligned edits. Only a proof confined to this owner can use it.
    pub(crate) single_owner_replacement: bool,
    /// A `{` or `}`-only changed line in the owner body (#22006).
    pub(crate) owner_brace_structure_changed: bool,
    pub(crate) old_owner: OldOwner,
    /// Another workspace file may replace a member of `Math` (#21469).
    pub(crate) math_patched_elsewhere: bool,
    /// Trimmed removed lines of the changed file that could have thrown the
    /// old side's error (#13827, [`removed_line_may_throw`]). The message pin
    /// needs every one of them to be the changed throw's own paired old line:
    /// content alignment can leave a moved or reshaped old throw unpaired,
    /// and another removed throw or call can carry a containing message.
    pub(crate) removed_throw_candidates: Vec<String>,
    /// Every changed file of the run, so a rule can read its old text.
    pub(crate) changes: std::sync::Arc<super::mock_payload_guard::Changes>,
    /// No removed line of the changed file bound the owner's name or a
    /// built-in error class to something else (#22006,
    /// [`super::throw_reach::removed_lines_keep_names`]).
    pub(crate) removed_lines_keep_names: bool,
    /// More exports of other modules call the owner than
    /// `MAX_CROSS_MODULE_ENTRIES`, so none were followed (#13592); a
    /// `no_static_path` finding says so.
    pub(crate) cross_module_fan_in_limited: bool,
    /// Exports that call the owner and that a test asserts on, when other
    /// tests call the owner itself (`tested_callers`).
    pub(crate) tested_callers: std::sync::Arc<TestedCallers<'a>>,
    /// No test relates to the owner, and a skipped one calls it (#20706): a
    /// `no_static_path` finding names that call.
    pub(crate) skipped_call: Option<super::skipped_calls::SkippedCall>,
    /// #18940: the owner read once as a lookup collection, for the rows that
    /// name a member no source spells.
    pub(crate) collection_member_scan: CollectionMemberScan,
    /// A test may reach the owner by a route ripr does not trace; a
    /// `no_static_path` finding reads as unknown instead.
    pub(crate) untraced_reach: Option<UntracedReach>,
    /// #21293: a test that uses something whose code leads to the owner, set
    /// only when no test relates to it.
    pub(crate) caller_reach: Option<super::caller_reach::CallerReach>,
    /// Test files load build output ripr could not tie to a source file
    /// (#21707): what a `no_static_path` finding says about it.
    pub(crate) untied_build_output: Option<super::build_output::UntiedBuildDisclosure>,
    /// Every path the diff changes (#18936). A related test in one of them
    /// may be new or re-expected, so nothing says it held before the edit.
    pub(crate) changed_paths: Vec<PathBuf>,
    /// `[languages.typescript] handwritten_files` of this diff run (#21649):
    /// the other-module scan reads the declared files too.
    pub(crate) handwritten_files: Vec<String>,
    /// The lines of the owner's file the diff added, and those it removed
    /// something before.
    pub(crate) changed_lines: Vec<usize>,
    /// The changed file before and after the diff (#12459), when the diff
    /// adds a line that opens an `if`.
    pub(crate) changed_module: Option<std::sync::Arc<super::added_guard_witness::ChangedModule>>,
    pub(super) named_object_sites: Vec<super::named_object_calls::Site>,
    /// The package's manifest declares a test runner ripr does not recognise
    /// (#16962), so an empty relation set does not establish that no test
    /// reaches the owner; a `no_static_path` finding becomes unknown and names
    /// it.
    pub(crate) unrecognized_runner: Option<String>,
    /// #21299: the old side of the file and what else runs the owner, for an
    /// owner in a file whose diff touches a `.value`.
    pub(crate) ref_write: Option<RefWriteFacts<'a>>,
}

/// What a claim about a Vue ref write needs beyond the owner's current source
/// (#21299).
#[derive(Clone)]
pub(crate) struct RefWriteFacts<'a> {
    /// The file before the edit; `None` when it cannot be rebuilt.
    pub(crate) old_source: Option<String>,
    pub(crate) removed_lines: Vec<crate::analysis::diff::ChangedLine>,
    /// A test file with no assertion ripr relates to the owner still loads
    /// the owner's module.
    pub(crate) loaded_by_other_tests: std::rc::Rc<dyn Fn() -> bool + 'a>,
}

impl RefWriteFacts<'_> {
    /// The one removed line that reads `text`, by its number in the old file.
    /// `at` is its place in the current file, for a line nothing replaced.
    fn old_line(&self, text: &str, at: Option<usize>) -> Option<usize> {
        let mut found = self.removed_lines.iter().filter(|removed| {
            removed.text.trim() == text.trim() && at.is_none_or(|at| removed.new_side_line == at)
        });
        let line = found.next()?.line;
        found.next().is_none().then_some(line)
    }
}

/// A route from a test to an owner no test is related to. Each variant
/// carries the finding's `missing` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum UntracedReach {
    /// A test loads modules by a computed path and a module it may load
    /// imports the owner (#18359).
    ComputedLoad(String),
    /// A test loads a component file ripr does not read (`.vue`, `.svelte`)
    /// and that component reaches the owner (#20700).
    Component(String),
}

impl UntracedReach {
    fn missing(&self) -> &str {
        match self {
            Self::ComputedLoad(missing) | Self::Component(missing) => missing,
        }
    }
}

pub(crate) fn owner_line_context<'a>(
    owner: &TypeScriptOwner,
    all_tests: &'a [TypeScriptTest],
    workspace_root: Option<&Path>,
    reexport_index: &ReExportIndex,
    relation_index: &'a RelationIndex,
    alias_map: Option<&TsAliasMap>,
) -> OwnerLineContext<'a> {
    let related_candidates = related_test_candidates(
        owner,
        all_tests,
        workspace_root,
        reexport_index,
        alias_map,
        relation_index,
    );
    let mock_paths = mock_paths_from_candidates(&related_candidates);
    let tested_callers = TestedCallers::beside(&related_candidates, all_tests, relation_index);
    // One relation-index enumeration feeds both named-limitation scans
    // (#10925); each used to enumerate the same candidates itself.
    let index_candidates = relation_index.candidates(owner, all_tests);
    let named_limitations_from_ownership: Vec<TypeScriptNamedLimitation> =
        if let Some(root) = workspace_root {
            named_limitations_for_unresolved_ownership_from_candidates(
                owner,
                &index_candidates,
                root,
                &related_candidates,
            )
        } else {
            Vec::new()
        };
    let named_limitations_from_spy: Vec<TypeScriptNamedLimitation> =
        named_limitations_for_spy_fabrication_from_candidates(
            owner,
            &index_candidates,
            reexport_index,
        );
    OwnerLineContext {
        related_candidates,
        several_owner_lines_changed: false,
        mock_paths,
        named_limitations_from_ownership,
        named_limitations_from_spy,
        added_guard: None,
        single_line_replacement: false,
        versions: None,
        result_reading: std::sync::OnceLock::new(),
        deleted_line: None,
        single_owner_replacement: false,
        owner_brace_structure_changed: false,
        old_owner: OldOwner::Unknown,
        math_patched_elsewhere: false,
        removed_throw_candidates: Vec::new(),
        changes: std::sync::Arc::default(),
        removed_lines_keep_names: false,
        cross_module_fan_in_limited: false,
        tested_callers: std::sync::Arc::new(tested_callers),
        skipped_call: None,
        collection_member_scan: CollectionMemberScan::default(),
        untraced_reach: None,
        caller_reach: None,
        untied_build_output: None,
        changed_paths: Vec::new(),
        handwritten_files: Vec::new(),
        changed_lines: Vec::new(),
        changed_module: None,
        named_object_sites: Vec::new(),
        unrecognized_runner: None,
        ref_write: None,
    }
}

/// `true` when `observed` (literals masked) calls `method` on a receiver of
/// `class`: `new Class(...).method(` directly, or `x.method(` where the test
/// body binds `x` to `new Class(...)`. A same-named method of another class
/// is not the decorated one.
pub(crate) fn ts_observes_decorated_method_call(
    observed: &str,
    test_body: &str,
    constructors: &[String],
    method: &str,
) -> bool {
    constructors
        .iter()
        .any(|class| observes_constructed_call(observed, test_body, class, method))
}

fn observes_constructed_call(observed: &str, test_body: &str, class: &str, method: &str) -> bool {
    let construct = format!("new {class}(");
    // A method replaced on the instance or prototype (`l.add = () => 99`,
    // `spyOn(l, "add")`, `defineProperty(l, "add", ...)`) bypasses the
    // decorator wrapper, so no assertion in this test sees it.
    let normalized = normalize_member_access(test_body);
    let test_body = normalized.as_str();
    let member = format!(".{method}");
    // Any use of the member other than a direct call (`l.add(...)`) is
    // refused: an assignment, destructuring target, `[l.add] = ...` or a
    // method passed as a value can all swap the wrapper out.
    let replaced = test_body.match_indices(&member).any(|(at, _)| {
        let after = &test_body[at + member.len()..];
        match after.chars().next() {
            Some(ch) if crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$' => false,
            Some('(') => false,
            _ => true,
        }
    }) || [
        "] =",
        "Object.assign(",
        "Object.setPrototypeOf(",
        "Reflect.set(",
        "__proto__",
    ]
    .iter()
    .any(|marker| test_body.contains(marker))
        || [
            format!("\"{method}\""),
            format!("'{method}'"),
            format!("`{method}`"),
        ]
        .iter()
        .any(|quoted| test_body.contains(quoted.as_str()));
    if replaced {
        return false;
    }
    // The asserted value must be the decorated call itself: a comparison,
    // `typeof`, ternary or `||` around it can hold for the edited result, or
    // never run the call.
    let mut observed = observed.trim();
    while let Some(inner) = observed
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .filter(|inner| matching_paren_end(&format!("({inner})"), 0) == Some(inner.len() + 1))
    {
        observed = inner.trim();
    }
    let observed = observed.strip_prefix("await ").unwrap_or(observed).trim();
    let call = format!("{member}(");
    if observed.starts_with(&construct) {
        let Some(close) = matching_paren_end(observed, construct.len() - 1) else {
            return false;
        };
        let rest = &observed[close + 1..];
        return rest.starts_with(&call)
            && matching_paren_end(rest, call.len() - 1) == Some(rest.len() - 1);
    }
    let Some(name_end) = observed.find('.') else {
        return false;
    };
    let name = &observed[..name_end];
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
        || !observed[name_end..].starts_with(&call)
        || matching_paren_end(&observed[name_end..], call.len() - 1)
            != Some(observed.len() - name_end - 1)
    {
        return false;
    }
    // The receiver is bound once, by `const name = new Class(...)`, and never
    // reassigned or redeclared in a nested scope.
    let declaration = format!("const {name} = {construct}");
    let declarations = ["const ", "let ", "var "]
        .iter()
        .map(|kw| test_body.matches(&format!("{kw}{name} ")).count())
        .sum::<usize>()
        + test_body.matches(&format!("{{ {name} ")).count()
        + test_body.matches(&format!("({name})")).count()
        + test_body.matches(&format!("({name},")).count()
        + test_body.matches(&format!(", {name})")).count()
        // Typed, optional, defaulted or bare-arrow parameters shadow the
        // receiver inside a callback (`(l: Other) => ...`, `l => ...`).
        + test_body.matches(&format!("({name}:")).count()
        + test_body.matches(&format!(", {name}:")).count()
        + test_body.matches(&format!("({name}?")).count()
        + test_body.matches(&format!(", {name}?")).count()
        + test_body.matches(&format!("({name} =")).count()
        + test_body.matches(&format!(", {name} =")).count()
        + test_body.matches(&format!("{name} =>")).count();
    let assignments = test_body
        .match_indices(name)
        .filter(|(at, _)| {
            let before = test_body[..*at].chars().next_back();
            let after = test_body[at + name.len()..].trim_start();
            before.is_none_or(|ch| {
                !(crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$' | '.'))
            }) && after.starts_with('=')
                && !after.starts_with("==")
                && !after.starts_with("=>")
        })
        .count();
    test_body.contains(&declaration) && declarations == 1 && assignments == 1
}

/// `body` without comments and without whitespace around `.` (`l . add`,
/// `l./* c */add`), so member names can be matched as contiguous text.
fn normalize_member_access(body: &str) -> String {
    let mut stripped = String::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    // Comment markers inside a string or template literal (`"http://x"`,
    // `"src/**/*.ts"`) are text, not comments: dropping the rest of the line
    // would hide a method replacement that follows. State confusion from a
    // quote inside a regex literal only keeps more text, which refuses more.
    let mut quote: Option<char> = None;
    while let Some(ch) = chars.next() {
        if let Some(open) = quote {
            stripped.push(ch);
            if ch == '\\' {
                if let Some(escaped) = chars.next() {
                    stripped.push(escaped);
                }
            } else if ch == open || (ch == '\n' && open != '`') {
                quote = None;
            }
            continue;
        }
        match (ch, chars.peek()) {
            ('"' | '\'' | '`', _) => {
                quote = Some(ch);
                stripped.push(ch);
            }
            ('/', Some('*')) => {
                chars.next();
                let mut prev = ' ';
                for next in chars.by_ref() {
                    if prev == '*' && next == '/' {
                        break;
                    }
                    prev = next;
                }
                stripped.push(' ');
            }
            ('/', Some('/')) => {
                for next in chars.by_ref() {
                    if next == '\n' {
                        break;
                    }
                }
                stripped.push('\n');
            }
            _ => stripped.push(ch),
        }
    }
    let mut out = String::with_capacity(stripped.len());
    let mut pending_space = false;
    for ch in stripped.chars() {
        if ch.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space && ch != '.' && !out.ends_with('.') {
            out.push(' ');
        }
        pending_space = false;
        out.push(ch);
    }
    out
}

/// Byte index of the `)` matching the `(` at `open`, or `None`.
fn matching_paren_end(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, ch) in text[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// `true` when `line` is inside the pass-through return a decorated-method
/// entry of `owner` recorded (`decorated_entries`).
fn decorated_return_changed(owner: &TypeScriptOwner, line: usize) -> bool {
    owner.module_entries.iter().any(|entry| {
        entry.decorated.as_ref().is_some_and(|decorated| {
            (decorated.return_start_line..=decorated.return_end_line).contains(&line)
        })
    })
}

/// Classify a changed line whose owning production owner was already
/// resolved. The per-changed-line driver resolves the owner against a
/// per-file index (#10021) so the hot loop does not re-scan the workspace
/// owner vec for every changed line; this entry point takes the resolved
/// owner directly. The lookup-owning sibling above keeps the scan semantics
/// for the deleted-lines closure and the test-only wrapper.
#[allow(
    clippy::too_many_arguments,
    reason = "13 structurally-distinct context tokens; bundling forces heap allocation; count is stable"
)]
pub(crate) fn classify_resolved_owner(
    file: &Path,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &TypeScriptOwner,
    owners: &[TypeScriptOwner],
    context: &OwnerLineContext<'_>,
    all_tests: &[TypeScriptTest],
    sources: Option<&std::collections::HashMap<PathBuf, String>>,
    workspace_root: Option<&Path>,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    alias_unavailable: Option<&TsAliasMapLoadGap>,
    ast_shape: Option<TypeScriptProbeShape>,
) -> Option<Finding> {
    // #22501: the two parsed guards share one literal arm. Its line and
    // any unpaired old line describe the same current predicate.
    if context.added_guard.as_ref().is_some_and(|guard| {
        guard.reflowed
            && guard.contains(line)
            && (context.deleted_line.is_some() || !guard.predicate(line))
    }) {
        return None;
    }
    // #17532: a module mock applies only to its own test file (and setup
    // files), so the `mocked_module` limit is file-scoped in `mock_scope`.
    // #20478: a changed `throw` behind an unchanged one-line guard is read
    // through the braced spelling of the same owner, by the same rules. The
    // finding names the `throw` statement, as for that spelling.
    // Only a lone replacement: with more edits the guard-entry rule drops
    // earlier exits, and the braced reading would credit calls that leave.
    let braced = context
        .single_line_replacement
        .then(|| {
            super::one_line_guard_throw::braced_guard_throw(owner, line, line_text, old_line_text)
        })
        .flatten();
    let classify = |line_text: &str,
                    old_line_text: Option<&str>,
                    owner: &TypeScriptOwner,
                    ast_shape: Option<TypeScriptProbeShape>| {
        super::mock_scope::classify_with_file_scoped_mocks(context, |context| {
            classify_resolved_owner_once(
                file,
                line,
                line_text,
                old_line_text,
                owner,
                owners,
                context,
                all_tests,
                sources,
                workspace_root,
                reexport_index,
                alias_map,
                alias_unavailable,
                ast_shape.clone(),
            )
        })
    };
    let Some(view) = braced else {
        return classify(line_text, old_line_text, owner, ast_shape);
    };
    // #22153: a built-in throw-class swap with an unchanged guard is read on
    // the real one-line line so throw-reach and class-pin facts use the paired
    // old/new text; the braced view keeps the throw line text alone and blocks
    // `typescript_error_class_pin`.
    let guard_unchanged =
        super::probe_shape::inline_guard_condition(line_text).is_some_and(|condition| {
            old_line_text.and_then(super::probe_shape::inline_guard_condition) == Some(condition)
        });
    // The AST shape of the one line is the guard's; the statement's own text
    // names its shape.
    let finding = classify(
        &view.statement,
        Some(&view.old_statement),
        &view.owner,
        None,
    );
    let unproven_credit = |finding: Option<&Finding>| {
        finding.is_some_and(|finding| finding.class == ExposureClass::Exposed)
            && !super::one_line_guard_throw::entry_is_witnessed(
                &view,
                owner,
                line,
                line_text,
                &context.related_candidates,
                reexport_index,
                alias_map,
                workspace_root,
            )
    };
    // Only the braced reading knows that no test enters the guard. There the
    // class cannot be checked yet, so its answer stands.
    let entered = finding
        .as_ref()
        .is_none_or(|finding| finding.ripr.infect.state != StageState::No);
    if guard_unchanged
        && entered
        && ErrorChangeFacts::read(Some(&view.old_statement), &view.statement)
            .swapped_builtin_class()
            .is_some()
    {
        let swapped = classify(
            line_text,
            old_line_text,
            owner,
            Some(TypeScriptProbeShape::new(
                ProbeFamily::ErrorPath,
                DeltaKind::Control,
            )),
        );
        // An earlier `throw` or an unread receiver can satisfy the check, so
        // credit needs the same witness as the braced reading (#20478).
        if unproven_credit(swapped.as_ref()) {
            return classify(line_text, old_line_text, owner, ast_shape);
        }
        return swapped;
    }
    let unproven_credit = unproven_credit(finding.as_ref());
    if unproven_credit
        && !finding.as_ref().is_some_and(|finding| {
            finding
                .evidence
                .iter()
                .any(|fact| fact.starts_with("typescript_error_class_pin: "))
        })
    {
        return classify(line_text, old_line_text, owner, ast_shape);
    }
    // #11034: the condition shares the changed line and does run, so an
    // unentered one-line guard is reported for its `throw`, not its line.
    finding.map(|mut finding| {
        // No guided repair starts here (RIPR-SPEC-0087): it would rest on the
        // braced rules, so the repaired check can fail on the new code, or
        // earn no credit under `entry_is_witnessed` and never close. The
        // packet projection refuses on the last fact. A built-in throw-class
        // swap with message-only tests is routed on the one-line line (#22153).
        let throw_class_swap = finding
            .evidence
            .iter()
            .any(|fact| fact.starts_with("typescript_error_class_pin: "));
        if finding.class != ExposureClass::Exposed && !throw_class_swap {
            finding.evidence.retain(|fact| {
                !fact.starts_with("typescript_error_message_pin: ")
                    && !fact.starts_with("typescript_error_class_pin: ")
            });
            finding
                .evidence
                .push("typescript_one_line_guard: no_guided_repair".to_string());
        }
        for note in &mut finding.missing {
            *note = note
                .replace(
                    "The changed line never runs",
                    "The changed throw never runs",
                )
                .replace("observe the changed line", "observe the changed throw");
        }
        finding
    })
}

/// One classification of a changed line under exactly `context`; see
/// [`classify_resolved_owner`].
#[allow(
    clippy::too_many_arguments,
    reason = "13 structurally-distinct context tokens; bundling forces heap allocation; count is stable"
)]
fn classify_resolved_owner_once(
    file: &Path,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &TypeScriptOwner,
    owners: &[TypeScriptOwner],
    context: &OwnerLineContext<'_>,
    all_tests: &[TypeScriptTest],
    sources: Option<&std::collections::HashMap<PathBuf, String>>,
    workspace_root: Option<&Path>,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    alias_unavailable: Option<&TsAliasMapLoadGap>,
    ast_shape: Option<TypeScriptProbeShape>,
) -> Option<Finding> {
    // RIPR-SPEC-0243 rule 21: a decorated-method reach observes only an edit
    // to the wrapper's pass-through return. Any other line of the decorator
    // keeps the reading it had before the relation existed.
    let decorated_gated: Vec<TypeScriptRelatedCandidate<'_>>;
    let has_decorated = context
        .related_candidates
        .iter()
        .any(|candidate| candidate.relation == TypeScriptRelationKind::DecoratedMethodCall);
    let return_changed = decorated_return_changed(owner, line);
    let related_candidates = if has_decorated {
        // On the return line the decorated tests are the only entry reach: an
        // ordinary exported caller's unrelated assertion (a shared token such
        // as `args`) must not lend the credit once the entry-only cap lifts.
        decorated_gated = context
            .related_candidates
            .iter()
            .filter(|candidate| {
                if return_changed {
                    candidate.relation != TypeScriptRelationKind::ModuleEntryCall
                } else {
                    candidate.relation != TypeScriptRelationKind::DecoratedMethodCall
                }
            })
            .copied()
            .collect();
        &decorated_gated
    } else {
        &context.related_candidates
    };
    // #17990: a test that replaces the changed member of an object-literal
    // owner (`vi.spyOn(api, "rate").mockReturnValue(..)`) runs the
    // replacement, so it is not related to this line.
    let object_member_gate =
        super::object_member_replacement::withhold(owner, line, related_candidates, workspace_root);
    let related_candidates = object_member_gate
        .as_ref()
        .map_or(related_candidates, |gate| &gate.kept);
    // RIPR-SPEC-0243 rule 9c (#21887): a comparison of the promise an
    // `async` owner returns with a literal is no exact-value check.
    let pending_demoted = super::pending_promise_guard::ts_pending_promise_demotions(
        owner,
        related_candidates,
        sources,
        reexport_index,
        alias_map,
        workspace_root,
    );
    let pending_missing = super::pending_promise_guard::ts_pending_promise_missing(
        owner,
        related_candidates,
        &pending_demoted,
        sources,
    );
    let written_candidates = related_candidates;
    let pending_rebound: Vec<TypeScriptRelatedCandidate<'_>>;
    let related_candidates = if pending_demoted.is_empty() {
        related_candidates
    } else {
        pending_rebound = ts_rebind_loose_literal_demotions(related_candidates, &pending_demoted);
        &pending_rebound
    };
    // RIPR-SPEC-0247 rule 2 (#17991): a loose `==` literal pin reads weak
    // for a change that may alter the value's type.
    let loose_demoted = ts_loose_literal_demotions(
        owner,
        related_candidates,
        line_text,
        old_line_text,
        context.single_line_replacement,
        alias_map,
        workspace_root,
    );
    let loose_rebound: Vec<TypeScriptRelatedCandidate<'_>>;
    let related_candidates = if loose_demoted.is_empty() {
        related_candidates
    } else {
        loose_rebound = ts_rebind_loose_literal_demotions(related_candidates, &loose_demoted);
        &loose_rebound
    };
    // #20322, #20323: an assertion whose two sides are the same owner call,
    // or whose asserted name is a nearer declaration, reads weak.
    let binding_demoted = asserted_binding_demotions(
        owner,
        related_candidates,
        line,
        line_text,
        old_line_text,
        context.single_line_replacement,
        sources,
        alias_map,
        workspace_root,
    );
    let binding_rebound: Vec<TypeScriptRelatedCandidate<'_>>;
    let related_candidates = if binding_demoted.tests.is_empty() {
        related_candidates
    } else {
        binding_rebound =
            ts_rebind_loose_literal_demotions(related_candidates, &binding_demoted.tests);
        &binding_rebound
    };
    // The changed line's probe family selects which assertion of each
    // related test the public row shows (#5525, RIPR-SPEC-0224): the same
    // `ts_oracle_kind_matches_seam` filter that `strongest_family_matching_oracle`
    // applies below, so a row never displays a wrong-family assertion while
    // classification judges another.
    // #11250: the AST-derived shape for this line wins when the single
    // parse produced one; absent facts (old-side lines, parse errors,
    // test-only paths) keep the line-text classification.
    // #11487: a function opened and closed on the changed line carries several
    // statements on it, so the AST fact keeps only the last one (a trailing
    // `return`). Read such a line by its first statement, as the same code
    // formatted over several lines would be read.
    let one_line_function = one_line_function_body(line_text).len() != line_text.len();
    // A comparison the line reading cannot name (`return a + 1 <= b;`), or that
    // another statement hides, is still the comparison the parse found, not a
    // value that any exact assertion observes (#22299).
    let one_line_shape = one_line_function
        .then(|| classify_probe_shape_detail(line_text))
        .filter(|shape| {
            shape.family == ProbeFamily::Predicate
                || ast_shape
                    .as_ref()
                    .is_none_or(|parsed| parsed.family != ProbeFamily::Predicate)
        });
    let probe_shape = if let Some(shape) = one_line_shape {
        shape
    } else {
        ast_shape.unwrap_or_else(|| classify_probe_shape_detail(line_text))
    };
    // A standalone default such as `ch = ' '` can look exactly like a
    // field write. Verify the changed initializer against both versions of
    // this owner's signature, so a same-spelled assignment in its body keeps
    // its own shape (#18139).
    let standalone_default = context.single_line_replacement
        && super::infection_shape::standalone_literal_default_changed(
            owner,
            line,
            line_text,
            old_line_text,
        );
    let probe_shape = if standalone_default {
        TypeScriptProbeShape::ambiguous_fallback()
    } else {
        probe_shape
    };
    // A one-line guard whose condition is unchanged was edited in its
    // statement (`if (n > 100) return n - 20;`), so the guard's boundary is not
    // the changed behavior. An exact array result can witness the changed
    // return itself (#18984). Never promote a test just for hitting the threshold.
    let probe_shape = if probe_shape.specific
        && inline_guard_condition(line_text).is_some_and(|condition| {
            old_line_text.and_then(inline_guard_condition) == Some(condition)
        })
        // Only `classify_resolved_owner` reads such a line as its `throw`, for
        // a swapped built-in class (#22153).
        && probe_shape.family != ProbeFamily::ErrorPath
    {
        if context.single_line_replacement
            && old_line_text.is_some_and(|old| {
                inline_array_return_witnessed(
                    owner,
                    line,
                    line_text,
                    old,
                    related_candidates,
                    alias_map,
                    workspace_root,
                )
            })
        {
            TypeScriptProbeShape::new(ProbeFamily::ReturnValue, DeltaKind::Value)
        } else {
            TypeScriptProbeShape::ambiguous_fallback()
        }
    } else {
        probe_shape
    };
    // RIPR-SPEC-0243 rule 15: a declared concise arrow is the owner's return
    // only when it declares the owner itself; a local arrow nested in the
    // owner binds another name and returns nothing.
    let probe_shape = if probe_shape.family == ProbeFamily::ReturnValue
        && declared_arrow_value_name(line_text).is_some_and(|name| name != owner.name)
    {
        TypeScriptProbeShape::ambiguous_fallback()
    } else {
        probe_shape
    };
    // RIPR-SPEC-0247 rule 5: a check of a `boolean` owner's answer reads as the
    // plain check it is equal to, on a changed condition or result.
    let decides_the_answer = |shape: &TypeScriptProbeShape| {
        matches!(
            shape.family,
            ProbeFamily::Predicate | ProbeFamily::ReturnValue
        )
    };
    let boolean_answers = if decides_the_answer(&probe_shape) {
        ts_boolean_answer_readings(
            owner,
            related_candidates,
            sources,
            alias_map,
            workspace_root,
        )
    } else {
        Vec::new()
    };
    let as_written = related_candidates;
    let plain_answers: Vec<TypeScriptRelatedCandidate<'_>>;
    let related_candidates = if boolean_answers.is_empty() {
        related_candidates
    } else {
        plain_answers = ts_rebind_loose_literal_demotions(related_candidates, &boolean_answers);
        &plain_answers
    };
    // RIPR-SPEC-0254 rule 1: a changed entry of a lookup table the owner
    // returns from is a return-value change, credited only under rule 2.
    let lookup_change = (!probe_shape.specific)
        .then(|| ts_lookup_table_change(owner, line_text, old_line_text))
        .flatten();
    // RIPR-SPEC-0243 rule 15: a compound assignment to the state the owner
    // returns is a return-value change.
    let returns_changed_state = !probe_shape.specific
        && lookup_change.is_none()
        && ts_returned_state_change(owner, line_text, old_line_text);
    // RIPR-SPEC-0243 rule 15: an edited arm of an unchanged returned
    // conditional is a return-value change when a strong exact assertion
    // calls the owner with an argument that selects the edited arm.
    let arm_change_witnessed = probe_shape.family == ProbeFamily::Predicate
        && ts_ternary_arm_change(owner, line_text, old_line_text).is_some_and(|change| {
            ts_arm_change_witnessed(
                &change,
                owner,
                related_candidates,
                reexport_index,
                alias_map,
                workspace_root,
            )
        });
    // RIPR-SPEC-0243 rule 15: a `<`/`<=` flip in a generator loop that yields
    // on every iteration adds or drops the final element; an exact assertion
    // on the whole drained sequence, from a call whose counter reaches the
    // bound, observes it.
    let loop_bound_witnessed = probe_shape.family == ProbeFamily::Predicate
        && ts_loop_bound_change(owner, line_text, old_line_text).is_some_and(|change| {
            ts_loop_bound_witnessed(
                &change,
                owner,
                related_candidates,
                alias_map,
                workspace_root,
            )
        });
    // RIPR-SPEC-0243 rule 15: a moved threshold of an unchanged returned
    // conditional is a return-value change when a strong exact assertion
    // calls the owner with an argument between the old and new threshold.
    let threshold_move_witnessed = probe_shape.family == ProbeFamily::Predicate
        && ts_ternary_threshold_move(owner, line_text, old_line_text).is_some_and(|change| {
            ts_threshold_move_witnessed(
                &change,
                owner,
                related_candidates,
                alias_map,
                workspace_root,
            )
        });
    // RIPR-SPEC-0243 decision 18: an update of a field the owner method writes
    // is a return-value change when a strong exact assertion reads that
    // field from an instance the test called the method on.
    let field_update_witnessed = !probe_shape.specific
        && lookup_change.is_none()
        && !returns_changed_state
        && ts_field_update_change(owner, line_text, old_line_text).is_some_and(|change| {
            !ts_field_has_accessor(&change, owner, owners)
                && ts_field_update_witnessed(&change, owner, related_candidates)
        });
    // #12463: an unwitnessed update of a field whose new value reads none of
    // the owner's parameters has no input to flip, so the strong-check advice
    // "exercise the changed branch with an input that flips it" would mislead
    // (the test overwrites the field, never calls the method, or reads an
    // accessor-backed field). Those keep the generic next step.
    let input_free_field_update = !probe_shape.specific
        && lookup_change.is_none()
        && !returns_changed_state
        && !field_update_witnessed
        && ts_field_update_change(owner, line_text, old_line_text).is_some()
        && {
            let masked_line = ts_mask_literals_and_comments(line_text);
            owner
                .params
                .iter()
                .all(|param| identifier_offsets(&masked_line, param).is_empty())
        };
    // #18992: a catch local can feed the exact public Error.message.
    let message_witnessed = context.single_line_replacement
        && owner.method_kind == TypeScriptMethodKind::Constructor
        && probe_shape.family == ProbeFamily::FieldConstruction
        && old_line_text.zip(sources).is_some_and(|(old, sources)| {
            super::constructor_message::witnessed(
                owner,
                (line, old, line_text),
                related_candidates,
                sources,
                alias_map,
                workspace_root,
            )
        });
    let replaced_line = unseen_change::ReplacedLine {
        number: line,
        text: line_text,
        old_text: old_line_text,
    };
    let calls_run = std::cell::RefCell::new(std::collections::BTreeMap::new());
    let returns_expected = |arguments: &[String], expected: &str| {
        let call = (arguments.to_vec(), expected.to_string());
        if let Some(answer) = calls_run.borrow().get(&call) {
            return *answer;
        }
        if calls_run.borrow().len() >= MAX_CALLS_RUN {
            return None;
        }
        let answer = unseen_change::ts_versions_that_return(
            &replaced_line,
            owner,
            arguments,
            expected,
            workspace_root,
        );
        calls_run.borrow_mut().insert(call, answer);
        answer
    };
    // Reconstructing the old source by replacing one line is valid only
    // when no other line changed. A second edit on this line is included.
    let refusal = std::cell::Cell::new(None);
    let checks = (context.single_line_replacement && probe_shape.family == ProbeFamily::Predicate)
        .then_some(TsReturnsExpected {
            run: &returns_expected,
            refusal: &refusal,
            // The text reader claims only one version can produce this text.
            require_different_returns: true,
        });
    // #21009, #21141: an exact assertion expects a text that only one version
    // of the changed line can give.
    let separating_observer = (!probe_shape.specific
        || probe_shape.family == ProbeFamily::Predicate)
        .then(|| {
            let row = match context.deleted_line {
                Some(deleted) => super::result_reach::Row::Deleted(deleted),
                None if context.single_line_replacement => super::result_reach::Row::Replaced,
                None => super::result_reach::Row::Added(line),
            };
            super::result_reach::observer(
                owner,
                (context.versions.as_ref()?, &context.result_reading),
                row,
                related_candidates,
                alias_map,
                workspace_root,
                checks,
            )
        })
        .flatten();
    let probe_shape = if lookup_change.is_some()
        || returns_changed_state
        || arm_change_witnessed
        || threshold_move_witnessed
        || loop_bound_witnessed
        || field_update_witnessed
        || message_witnessed
        || separating_observer.is_some()
    {
        TypeScriptProbeShape::new(ProbeFamily::ReturnValue, DeltaKind::Value)
    } else {
        probe_shape
    };
    // #10157: additional credit only after receiver identity and spy order
    // have been established together. Generic oracle projection is unchanged.
    let counted_removal = !probe_shape.specific
        && context.single_line_replacement
        && super::call_removal_guard::removed_method_call(line_text, old_line_text).is_some_and(
            |removed| {
                super::call_removal_guard::call_count_pins_removed_call(
                    &removed,
                    line_text,
                    owner,
                    related_candidates,
                    alias_map,
                    workspace_root,
                ) && owner.source_text.as_deref().is_some_and(|source| {
                    super::mock_payload_guard::runs_changed_line_once(
                        source,
                        &owner.name,
                        line_text,
                    )
                })
            },
        );
    // #12463: a deleted call has no branch and no input that flips it, so the
    // strong-check "flip the changed branch" advice never applies, whether or
    // not the removal was counted above (fail closed).
    let removed_call_change =
        super::call_removal_guard::removed_method_call(line_text, old_line_text).is_some()
            || super::call_removal_guard::replaced_call_with_discard(line_text, old_line_text);
    let probe_shape = if counted_removal {
        TypeScriptProbeShape::new(ProbeFamily::CallDeletion, DeltaKind::Effect)
    } else {
        probe_shape
    };
    let related_candidates = if decides_the_answer(&probe_shape) {
        related_candidates
    } else {
        as_written
    };
    // #21925: a field initializer only supplies the threshold for the
    // particular fresh receiver checked by this assertion.
    let field = if !related_candidates.is_empty()
        && probe_shape.specific
        && probe_shape.family == ProbeFamily::Predicate
        && matches!(owner.owner_kind, OwnerKind::Method | OwnerKind::ClassMethod)
        && owner.file.extension().is_some_and(|ext| ext == "ts")
        && line_text.contains('.')
        && let Some(old) = old_line_text
    {
        class_field::assess(
            (line, line_text, old),
            owner,
            sources.filter(|_| {
                owner.owner_kind == OwnerKind::Method
                    && context.single_line_replacement
                    && context.collection_member_scan.workspace_read_complete
                    && matches!(
                        ts_predicate_boundary(&probe_shape, line_text),
                        TsPredicateBoundary::Parsed { .. }
                    )
            }),
            direct_comparison::Workspace {
                root: workspace_root,
                alias_map,
            },
            related_candidates,
        )
    } else {
        None
    };
    let field_order = field
        .as_ref()
        .and_then(|reading| reading.observer_order.as_ref());
    let related_candidates = field_order.unwrap_or(related_candidates);
    // A write to the flag captured by a returned closure changes the
    // callback count. Limit this line's view to that effect so an unrelated
    // result assertion cannot stand in for a count on the wrapped callback.
    let closure_count = (context.single_line_replacement
        && probe_shape.family == ProbeFamily::FieldConstruction)
        .then(|| super::returned_closure_count::before_count(owner, line, old_line_text, line_text))
        .flatten();
    let closure_tests;
    let closure_candidates;
    let (probe_shape, related_candidates) = if let Some(expected) = closure_count {
        closure_tests = super::returned_closure_count::observer_tests(
            related_candidates,
            owner,
            expected,
            sources,
            workspace_root,
        );
        closure_candidates = related_candidates
            .iter()
            .copied()
            .zip(&closure_tests)
            .map(|(mut candidate, test)| {
                candidate.test = test;
                candidate
            })
            .collect::<Vec<_>>();
        (
            TypeScriptProbeShape::new(ProbeFamily::SideEffect, DeltaKind::Effect),
            &closure_candidates,
        )
    } else {
        (probe_shape, related_candidates)
    };
    // #21405: tests that call the inner function holding the changed line lead
    // equally related, equally strong tests that only reach the outer owner.
    let callers_first =
        super::enclosing_member::callers_first(owner, line, related_candidates, workspace_root);
    let related_candidates = callers_first.as_ref().unwrap_or(related_candidates);
    let mut row_evidence: Vec<_> = related_candidates
        .iter()
        .map(|&candidate| row_evidence::RowEvidence::new(candidate, Some(&probe_shape.family)))
        .collect();
    let mut related: Vec<_> = row_evidence
        .iter()
        .map(related_tests::project_row)
        .collect();
    let guard = context.added_guard.as_deref().filter(|g| g.contains(line));
    // An alternate spelling can retain a return observation only if
    // the existing return classifier credits it. Keep the matching
    // row for display, without promoting the predicate or the result.
    let retained_observer = guard
        .filter(|g| g.return_only && !g.predicate(line))
        .and_then(|g| {
            related_candidates
                .iter()
                .enumerate()
                .find_map(|(index, candidate)| {
                    Some((index, candidate.test, g.observer(*candidate)?))
                })
        });
    let guard = guard.filter(|_| retained_observer.is_none());
    let predicate_guard = guard.filter(|g| g.predicate(line));
    let mut guard_observer = None;
    if let Some(guard) = guard {
        for (index, (row, projected)) in row_evidence.iter_mut().zip(&mut related).enumerate() {
            let observer = if guard.return_only {
                None
            } else {
                guard.observer(row.candidate)
            };
            if predicate_guard.is_some() {
                row.activation = if observer.is_some() {
                    TypeScriptPredicateActivation::Witnessed
                } else {
                    TypeScriptPredicateActivation::Unresolved
                };
            }
            if let Some(assertion) = observer {
                row.project_credit(projected, assertion, OracleKind::ExactValue);
                guard_observer.get_or_insert((index, row.candidate.test, assertion));
            }
        }
    }
    let display_observer = guard_observer.or(retained_observer);
    let bun_array_buffer_facts = collect_related_bun_array_buffer_facts(related_candidates);
    let bun_bridge_hints = collect_related_bun_bridge_hints(&bun_array_buffer_facts);
    let hook_edit = old_line_text
        .filter(|_| context.single_line_replacement)
        .and_then(|old| {
            super::react_hook_edit::read(owner, sources?.get(file)?, line, line_text, old)
        });
    let mut static_limit =
        static_limit_for_change(line_text, owner, &context.mock_paths, hook_edit.as_ref());
    // Ownership-resolution limitations (RIPR-SPEC-0085 §PR6):
    // Emitted when a cross-package test references the owner by name but is
    // excluded by the package-local filter — the target is unresolvable.
    // Only active when workspace_root is supplied (i.e. in the live pipeline).
    let named_limitations_from_ownership = &context.named_limitations_from_ownership;
    // Spy-fabrication limitation (#4103 shape 4): a test that spies on the
    // owner and fabricates its return value observes the fabrication, not the
    // changed sink. Additive disclosure; the relation gate separately refuses
    // the trusted relation for such tests.
    let named_limitations_from_spy = &context.named_limitations_from_spy;

    // Path-alias unresolved disclosure (RIPR-SPEC-0099 always-on honesty):
    // When a test has a non-relative, name-matched import that was NOT credited
    // as an owner relation, emit the limitation to explain the potential gap.
    // This fires regardless of `resolve_tsconfig_paths` (always-on disclosure).
    // The `related` vec is not yet computed at this point; use `related_candidates`
    // to derive which tests were actually credited.
    let credited_test_files: std::collections::HashSet<PathBuf> = related_candidates
        .iter()
        .map(|c| c.test.file.clone())
        .collect();
    // A method no call can reach (overwritten by a later member, rule 26,
    // shadowed by a same-named field, rule 28, or replaced by an assignment,
    // rule 29) has its own no-reach cause; a same-named package import in
    // some test must not replace it (#16306).
    let unreachable_method = matches!(
        owner.method_kind,
        TypeScriptMethodKind::Overwritten
            | TypeScriptMethodKind::FieldShadowed
            | TypeScriptMethodKind::ReplacedInConstructor
            | TypeScriptMethodKind::ReplacedByAssignment
            | TypeScriptMethodKind::PrototypeWritten
    );
    let alias_gap: Option<TsAliasGapDisclosure> = if unreachable_method {
        None
    } else {
        alias_gap_for_unresolved_import(
            owner,
            all_tests,
            |test| credited_test_files.contains(&test.file),
            alias_map,
            alias_unavailable,
            workspace_root,
        )
    };
    // #21707: build output the tests load may hide a test of this owner. A
    // method no call can reach keeps its own cause.
    let untied_build_output = context
        .untied_build_output
        .as_ref()
        .filter(|_| !unreachable_method);
    // Ghost relative import disclosure (#4104-C): when an uncredited test
    // name-calls the owner through a relative specifier that resolves to no
    // workspace file, the exclusion is correct but was silent — name it.
    let named_limitations_from_relative_import: Vec<TypeScriptNamedLimitation> =
        if let Some(root) = workspace_root {
            named_limitations_for_relative_import_unresolved(
                owner,
                all_tests,
                |test| credited_test_files.contains(&test.file),
                root,
                alias_map,
            )
        } else {
            Vec::new()
        };
    // Oracle-based limitations fire from oracle-eligible candidates even when
    // there is no static_limit. We always compute them; they are empty when there
    // are no oracle-eligible candidates or no qualifying assertions.
    let argument_witnesses = super::argument_boundary::witnesses(
        &probe_shape.family,
        (
            line,
            line_text,
            old_line_text.filter(|_| context.single_owner_replacement),
        ),
        owner,
        related_candidates,
        alias_map,
        workspace_root,
        sources.filter(|_| context.single_line_replacement),
    );
    let named_limitations_from_oracle = named_limitations_for_oracle_candidates(
        owner,
        related_candidates,
        &probe_shape.family,
        &argument_witnesses.rows,
    );
    let has_oracle_eligible_relation = related_candidates
        .iter()
        .any(|candidate| candidate.relation.uses_oracle());
    let unresolved_default_object = !related_candidates.is_empty()
        && related_candidates.iter().all(|candidate| {
            candidate.relation == TypeScriptRelationKind::UnresolvedDefaultObjectCall
        });
    // Reach only through a same-module entry (an exported wrapper or factory
    // product that calls the owner) is indirect: the entry's assertions see
    // the owner's effect only after the entry's own code. Such reach is never
    // `exposed` (that needs a relation that calls the owner): an exact oracle
    // reads `static_unknown`, a weak one stays `weakly_exposed`.
    let reach_only_through_module_entry = has_oracle_eligible_relation
        && related_candidates
            .iter()
            .filter(|candidate| candidate.relation.uses_oracle())
            .all(|candidate| candidate.relation == TypeScriptRelationKind::ModuleEntryCall);
    // #13592: reach only through exports of OTHER modules that call the owner
    // by an imported binding is two modules removed from the assertion, so a
    // weak oracle there is unknown too, never an actionable gap.
    let reach_only_through_cross_module_entry = reach_only_through_module_entry
        && related_candidates
            .iter()
            .filter(|candidate| candidate.relation.uses_oracle())
            .all(|candidate| {
                module_entry_reach_is_cross_module_only(
                    candidate,
                    owner,
                    reexport_index,
                    alias_map,
                    workspace_root,
                )
            });
    // #13592: reach whose every path passes a closure edge (the owner, or a
    // function on the way to it, is passed or stored as a value) or another
    // module's export. When, or whether, the value runs is not modeled, so
    // any oracle there reads unknown.
    let reach_only_through_opaque_entry = reach_only_through_module_entry
        && related_candidates
            .iter()
            .filter(|candidate| candidate.relation.uses_oracle())
            .all(|candidate| {
                module_entry_reach_is_opaque_only(
                    candidate,
                    owner,
                    reexport_index,
                    alias_map,
                    workspace_root,
                )
            });
    let reach_through_closure_entry = reach_only_through_opaque_entry
        && related_candidates
            .iter()
            .filter(|candidate| candidate.relation.uses_oracle())
            .any(|candidate| {
                module_entry_reach_includes_closure(
                    candidate,
                    owner,
                    reexport_index,
                    alias_map,
                    workspace_root,
                )
            });
    // Mixed entry reach: some related test reaches the owner through another
    // module's export, but not every one does, so neither "same-module" nor
    // "cross-module" alone describes it.
    let reach_through_mixed_module_entries = reach_only_through_module_entry
        && !reach_only_through_cross_module_entry
        && related_candidates
            .iter()
            .filter(|candidate| candidate.relation.uses_oracle())
            .any(|candidate| {
                module_entry_reach_includes_cross_module(
                    candidate,
                    owner,
                    reexport_index,
                    alias_map,
                    workspace_root,
                )
            });
    // Owner-call evidence is broader than trusted relation credit: a test
    // whose relation was denied by the #4102/#4103 gates still observes an
    // owner-name call, so its oracle classification and missing-discriminator
    // messaging stay readable. Only the exposure/boundary-witness decision
    // above consumes `has_oracle_eligible_relation`.
    let has_owner_call_evidence = related_candidates
        .iter()
        .any(|candidate| candidate_observes_owner_call(candidate));

    // RIPR-SPEC-0104: compute strongest_strength/strongest_kind at the
    // ASSERTION level, filtered by probe_family↔oracle_kind match.
    //
    // The former approach iterated `related: Vec<RelatedTest>` whose oracle_kind
    // was already collapsed to the test's overall-strongest assertion via
    // `strongest_assertion()`. That collapsed kind may be wrong-family:
    // e.g. a test with `.toThrow(DiscountError)` (Strong, ErrorPath-matching)
    // AND `.toBeGreaterThan(0)` (Weak, ReturnValue-matching) collapses to
    // `ExactErrorVariant/Strong`, which then falsely promoted a ReturnValue
    // seam to `Exposed / strong_oracle_observed`.
    //
    // We now iterate `related_candidates` (which carry the full `.test.assertions`
    // slice) and filter each assertion by `ts_oracle_kind_matches_seam`. This
    // lets a multi-assertion test contribute its family-matching assertion even
    // when its overall-strongest assertion is wrong-family (anti-over-correction).
    // RIPR-SPEC-0243 rule 4: an error payload that passes on both versions
    // of the changed line reads `broad_error` / weak for this change.
    let changed_fields = ts_changed_object_fields(old_line_text, line_text).or_else(|| {
        ts_changed_multiline_object_fields(
            owner.source_text.as_deref(),
            line.checked_sub(owner.source_start_line()),
            old_line_text,
            line_text,
        )
    });
    let unchanged_shorthand = ts_unchanged_shorthand_sibling(old_line_text, line_text);
    // #17980 reads the old and the new literal as the whole change, which
    // holds only when the diff replaces this one line: a second changed line
    // (an earlier `return` the same edit removes) can be what the test read.
    let changed_return = context
        .single_line_replacement
        .then(|| {
            ts_changed_return_literal(owner, old_line_text, line_text).or_else(|| {
                ts_changed_return_field(
                    owner,
                    line.checked_sub(owner.source_start_line()),
                    old_line_text,
                    line_text,
                )
            })
        })
        .flatten();
    let key_change = ts_object_key_change(old_line_text, line_text);
    let constant_key = sources
        .and_then(|sources| sources.get(file))
        .filter(|_| !related_candidates.is_empty())
        .and_then(|source| {
            super::constant_key_guard::ConstantKeyPath::read(owner, file, source, line)
        });
    let changed_field = changed_fields
        .as_ref()
        .and_then(|fields| (fields.len() == 1).then(|| fields[0].clone()));
    let error_facts = ErrorChangeFacts::read(old_line_text, line_text).with_owner_source(
        owner.source_text.as_deref(),
        &owner.params,
        line_text,
        Some(line),
        owner
            .source_text
            .as_ref()
            .map(|_| owner.source_start_line()),
    );
    let checks_an_error = related_candidates.iter().any(|candidate| {
        candidate
            .test
            .assertions
            .iter()
            .any(|assertion| assertion.oracle_kind == OracleKind::ExactErrorVariant)
    });
    let mut error_facts = error_facts;
    if checks_an_error {
        error_facts.handed_out =
            super::enclosing_member::handed_out_functions(owner, line, workspace_root);
    }
    // #20319: only a `rejects.toMatchObject` payload asks which properties of
    // the thrown error the edit moves.
    let matches_rejected_object = context.single_line_replacement
        && related_candidates.iter().any(|candidate| {
            candidate.test.assertions.iter().any(|assertion| {
                assertion.error_payload.as_ref().is_some_and(|payload| {
                    payload.kind == TypeScriptErrorPayloadKind::RejectsMatchObject
                })
            })
        });
    let error_facts = if matches_rejected_object {
        error_facts.with_moved_error_keys(&owner.file, line, old_line_text, line_text, || {
            crate::analysis::committed_source::read_source_bytes(workspace_root?, &owner.file)
                .ok()
                .flatten()
                .and_then(super::decode_source_bytes)
        })
    } else {
        error_facts
    };
    // RIPR-SPEC-0247 rule 1 reads the owner body only when an effect seam
    // has a related mock payload to credit.
    let reads_mock_payload = matches!(
        probe_shape.family,
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion
    ) && related_candidates.iter().any(|candidate| {
        candidate
            .test
            .assertions
            .iter()
            .any(|assertion| assertion.mock_payload.is_some())
    });
    // The owner's parsed source, so a committed-history diff reads the same
    // bytes the owner was extracted from (not the worktree).
    let owner_body = reads_mock_payload
        .then_some(owner.source_text.as_deref())
        .flatten();
    let mut mock_facts = MockCallFacts::read(line_text, owner_body, &owner.name, &owner.params);
    mock_facts.mark_line_added(old_line_text.is_none());
    mock_facts.prove_separation(
        old_line_text,
        line_text,
        &context.old_owner,
        owner,
        related_candidates,
    );
    // RIPR-SPEC-0247 rule 4: a spy on an exported module object the changed
    // line calls. The module and the test files are read as the owner was
    // (committed history reads HEAD), so the file checks see the same text
    // as the test bodies.
    if let (true, Some(root)) = (reads_mock_payload, workspace_root) {
        let module_source = crate::analysis::committed_source::read_source_bytes(root, &owner.file)
            .ok()
            .flatten()
            .and_then(super::decode_source_bytes)
            .map(super::bounded_read::normalize_crlf);
        mock_facts.read_module_object_calls(
            line_text,
            owner_body,
            &owner.name,
            &owner.params,
            owner.start_line,
            module_source
                .as_deref()
                .map(|source| (source, source_type_for(&owner.file))),
        );
        mock_facts.admit_spy_files(
            related_candidates
                .iter()
                .filter(|candidate| candidate.relation.uses_oracle())
                .map(|candidate| candidate.test),
            |test_file| {
                crate::analysis::committed_source::read_source_bytes(root, test_file)
                    .ok()
                    .flatten()
                    .and_then(super::decode_source_bytes)
                    .map(super::bounded_read::normalize_crlf)
            },
            |import, test_file| {
                import_source_matches_owner(import, test_file, owner, alias_map, workspace_root)
            },
        );
        if let (Some(module), Some(sources)) = (module_source.as_deref(), sources) {
            let modules =
                super::mock_payload_guard::Modules::new(root, sources, alias_map, &context.changes);
            mock_facts.read_new_default(
                line_text,
                owner_body,
                &super::mock_payload_guard::OwnerModule {
                    name: &owner.name,
                    file: &owner.file,
                    module,
                    modules: &modules,
                },
                related_candidates
                    .iter()
                    .filter(|candidate| candidate.relation.uses_oracle())
                    .map(|candidate| candidate.test.file.as_path()),
                |test_file| {
                    crate::analysis::committed_source::read_source_bytes(root, test_file)
                        .ok()
                        .flatten()
                        .and_then(super::decode_source_bytes)
                        .map(super::bounded_read::normalize_crlf)
                },
            );
        }
    }
    if reads_mock_payload {
        project_credited_mock_rows(&mut related, &mut row_evidence, &mock_facts);
    }
    let mut pin_facts = ts_instance_class_facts(
        &probe_shape.family,
        line_text,
        owner,
        related_candidates,
        alias_map,
        workspace_root,
    );
    pin_facts.extend(ts_match_object_facts(
        &probe_shape.family,
        line_text,
        owner,
        related_candidates,
        alias_map,
        workspace_root,
    ));
    pin_facts.extend(ts_typed_loose_number_facts(
        owner,
        related_candidates,
        alias_map,
        workspace_root,
    ));
    pin_facts.extend(ts_throw_boundary_pin_facts(
        &probe_shape.family,
        line_text,
        old_line_text
            .filter(|_| context.single_line_replacement)
            .map(|old| (line, old)),
        owner,
        related_candidates,
        alias_map,
        workspace_root,
    ));
    if probe_shape.family == ProbeFamily::ReturnValue
        && owner
            .default_object_keys
            .iter()
            .any(|key| key != &owner.name)
    {
        pin_facts.extend(ts_changed_return_separating_pins(
            &probe_shape.family,
            line,
            line_text,
            old_line_text,
            context.single_line_replacement,
            ChangedReturnScope {
                boundary_was_read: false,
                math_patched_elsewhere: context.math_patched_elsewhere,
            },
            owner,
            related_candidates,
            alias_map,
            workspace_root,
        ));
    }
    pin_facts.extend(ts_close_to_pin_facts(
        &probe_shape.family,
        line,
        line_text,
        old_line_text,
        owner,
        related_candidates,
        alias_map,
        workspace_root,
    ));
    // #17571: a Testing Library screen query for rendered text the edit
    // adds or removes pins that text exactly.
    pin_facts.extend(super::rtl_screen_query::ts_rtl_screen_query_facts(
        &probe_shape.family,
        line_text,
        old_line_text,
        context.single_owner_replacement,
        owner,
        related_candidates,
    ));
    // RIPR-SPEC-0471: what each related test sees of a component before and
    // after the change.
    let render_reading = if context.single_line_replacement {
        ts_render_reading(
            workspace_root,
            owner,
            (line, old_line_text, line_text),
            related_candidates,
        )
    } else {
        None
    };
    let mut display_observer = display_observer;
    if let Some(TsRenderReading::Seen(test, assertion)) = &render_reading {
        pin_facts.credit(&test.file, assertion);
        // The row, the card and the oracle name the check that notices the
        // change, not a stronger one beside it that does not.
        for (index, (row, projected)) in row_evidence.iter_mut().zip(&mut related).enumerate() {
            if display_observer.is_none() && std::ptr::eq(row.candidate.test, *test) {
                row.project_credit(projected, assertion, OracleKind::ExactValue);
                display_observer = Some((index, *test, *assertion));
            }
        }
    }
    if !pin_facts.is_empty() {
        project_credited_pin_rows(&mut related, &mut row_evidence, &pin_facts);
    }
    let named_limitations_from_listed_field = ts_match_object_listed_field_limitation(
        &probe_shape.family,
        line_text,
        old_line_text,
        related_candidates,
        &pin_facts,
    );
    let push_facts = if matches!(probe_shape.family, ProbeFamily::SideEffect) {
        super::push_argument_guard::PushArgumentFacts::read(
            old_line_text,
            owner,
            related_candidates,
        )
        .with_unseen_write(old_line_text, line_text, owner)
        .with_callback_argument(
            old_line_text,
            line_text,
            &context.old_owner,
            owner,
            related_candidates,
        )
    } else {
        super::push_argument_guard::PushArgumentFacts::default()
    }
    .with_single_value(
        &probe_shape.family,
        line,
        old_line_text,
        line_text,
        owner,
        workspace_root,
    );
    let returned_array_pins = if context.single_line_replacement
        && matches!(probe_shape.family, ProbeFamily::SideEffect)
    {
        super::returned_array_effect::ts_returned_array_effect_pins(
            line,
            line_text,
            old_line_text,
            owner,
            related_candidates,
            alias_map,
            workspace_root,
        )
    } else {
        PinFacts::default()
    };
    let push_raw_eligible =
        ts_push_raw_eligible(related_candidates, &push_facts, &probe_shape.family);
    let (strongest_strength, strongest_kind) = strongest_family_matching_oracle(
        &probe_shape.family,
        OwnerImportScope {
            owner,
            alias_map,
            workspace_root,
        },
        related_candidates,
        &error_facts,
        &mock_facts,
        &pin_facts,
        &push_facts,
    );
    let mock_payload_oracle = related_mock_payload_oracle(&related);
    let error_payload_callback_mismatch = related_candidates_error_payload_callback_mismatch(
        related_candidates,
        owner,
        alias_map,
        workspace_root,
    );

    // Move flow_sink computation here so it is available to the observation
    // guard and the missing_discriminators gate below (RIPR-SPEC-0098).
    let flow_sink = typescript_flow_sink_for(&probe_shape, owner, line, line_text);

    // RIPR-SPEC-0098: observation guard — fires BEFORE promoting to Exposed.
    // When the strong-oracle precondition would hold, verify that at least one
    // strong assertion actually observes the changed sub-expression.  When this
    // proof fails, fall through to the downgraded WeaklyExposed arm instead.
    //
    // RIPR-SPEC-0027 boundary witness: a changed predicate is only `Exposed`
    // when a strong assertion observes an owner call at the changed boundary,
    // and an ambiguous fallback shape is never `Exposed`.
    let strong_oracle_present = strongest_strength >= OracleStrength::Strong.rank();
    // #5527: activation is computed per related test, and the finding-wide
    // witness reduces those rows. The module-derived boundary fact is what
    // lets a row establish a definite miss; it reads and parses the owner's
    // module, so it is loaded only when some row is still unresolved, and
    // the same value later feeds the boundary-input evidence line.
    // #10399: the boundary is the comparison the edit changed, never a
    // neighbouring one on the same line.
    // #22229: an edit between `==` and `===` in an assigned or returned value
    // moves the same boundary as one in a condition.
    let value_strictness = matches!(
        probe_shape.family,
        ProbeFamily::FieldConstruction | ProbeFamily::ReturnValue
    )
    .then_some(old_line_text)
    .flatten()
    .and_then(|old| super::strictness_edit::ValueEdit::read(owner, line, old, line_text))
    // A returned `a == b` has its own reader: both versions are evaluated at
    // the tested inputs.
    .filter(|edit| probe_shape.family != ProbeFamily::ReturnValue || !edit.has_no_constant())
    .filter(|edit| !edit.is_kind_check());
    let boundary_shape = if value_strictness.is_some() {
        TypeScriptProbeShape::new(ProbeFamily::Predicate, probe_shape.delta.clone())
    } else {
        probe_shape.clone()
    };
    let (selected, column) = match &value_strictness {
        Some(edit) => (std::borrow::Cow::Borrowed(edit.equality()), None),
        None => boundary_selection::changed_boundary(
            file,
            &probe_shape.family,
            old_line_text,
            line_text,
        ),
    };
    let operand_on_line = column.is_none_or(|column| {
        boundary_selection::comparison_starts_at_column(owner, line, line_text, column)
    });
    let boundary_text = if operand_on_line {
        selected.as_ref()
    } else {
        ""
    };
    // #20482: a comparison of a local no call argument can equal.
    let boundary_on_local = boundary_shape
        .specific
        .then(|| {
            super::local_boundary_operand::LocalComparison::read(
                boundary_text,
                old_line_text,
                line_text,
                owner,
                line,
            )
        })
        .flatten();
    // #18978: when the edit changes only a comparison's constant, the old
    // and new code agree at the new constant; the discriminating input
    // comes from both constants, or the boundary is withheld.
    // Another edit in the file (a changed branch result) can make the input
    // between the constants answer alike: name it only for a lone edit.
    let changed_constant = match &value_strictness {
        Some(edit) => Some(changed_strictness(edit.old_equality(), edit.equality())),
        None => typescript_changed_constant(
            file,
            &probe_shape.family,
            old_line_text,
            line_text,
            boundary_text,
        ),
    }
    .map(|change| {
        if context.single_line_replacement {
            change
        } else {
            TsChangedConstant::Underived
        }
    });
    // #20481: an edit from `==` to `===` is told apart only by a value that is
    // loosely but not strictly equal to the constant.
    let strictness = changed_constant
        .as_ref()
        .and_then(|change| change.strictness_inputs())
        .and_then(|inputs| {
            super::strictness_edit::StrictnessEdit::read(
                owner,
                line,
                line_text,
                boundary_text,
                value_strictness.as_ref(),
                inputs,
            )
        });
    let changed_constant = changed_constant.map(|change| match &strictness {
        Some(edit) => change.with_strictness_inputs(edit.inputs()),
        None if change.strictness_inputs().is_some() => TsChangedConstant::Underived,
        None => change,
    });
    // #22276: `x === 10` and `x >= 10` agree at 10 too.
    let call_differs = |arguments: &[String]| {
        unseen_change::ts_call_tells_versions_apart(
            &replaced_line,
            owner,
            arguments,
            workspace_root,
        )
    };
    let runs_decide = context.single_line_replacement
        && old_line_text.is_some_and(|old| edits_one_comparison(line, old, line_text, owner));
    let changed_operator = (changed_constant.is_none()
        && context.single_line_replacement
        && probe_shape.family == ProbeFamily::Predicate)
        .then(|| {
            typescript_changed_operator(
                old_line_text,
                line_text,
                boundary_text,
                &|subject, input| {
                    differs_beside_tested_calls(
                        subject,
                        input,
                        OwnerImportScope {
                            owner,
                            alias_map,
                            workspace_root,
                        },
                        related_candidates,
                        &call_differs,
                    )
                },
            )
        })
        .flatten();
    let operator_differs: Option<TsCallDiffers<'_>> =
        changed_operator.is_some().then_some(&call_differs);
    let changed_constant = changed_constant.or(changed_operator);
    let label_text = changed_constant
        .as_ref()
        .map_or(boundary_text, TsChangedConstant::boundary_text);
    let label_text = predicate_guard.map_or(label_text, added_guard::Guard::label);
    let witness_literals = changed_constant
        .as_ref()
        .and_then(TsChangedConstant::witness_literals);
    // A derived input must distinguish the changed comparison. A test
    // can still pin a boundary across a rewrite such as `x >= 10` to
    // `10 <= x`, where both versions should pass. An assertion that fails
    // on both versions remains unusable in either case.
    let boundary_checks = checks.map(|checks| TsReturnsExpected {
        require_different_returns: witness_literals.is_some(),
        ..checks
    });
    let adjust_fact =
        |fact: Option<TypeScriptBoundaryFact>| match (predicate_guard, &changed_constant) {
            (Some(guard), _) => fact.and_then(|fact| guard.adjust_fact(fact)),
            (_, Some(change)) => fact.and_then(|fact| change.adjust_fact(fact)),
            _ => fact,
        };
    let predicate_boundary = match &changed_constant {
        // Running both versions needs no named input.
        Some(TsChangedConstant::Underived) if operator_differs.is_none() => {
            TsPredicateBoundary::Unparsed
        }
        _ => ts_predicate_boundary(&boundary_shape, boundary_text),
    };
    // The generic boundary may skip a new guard or leave its result unchanged.
    let predicate_boundary =
        predicate_guard.map_or(predicate_boundary, |_| TsPredicateBoundary::Unparsed);
    // #12281: the negation sends every input down the other branch only when
    // every call evaluates the guard, so it must also be the first statement
    // of the owner's own body.
    let boundary_is_equality_negation =
        typescript_changed_boundary_is_equality_negation(
            file,
            &probe_shape.family,
            old_line_text,
            line_text,
        ) && typescript_changed_line_is_first_body_statement(owner, line);
    // #11256: a boundary operand no test call can set names its own limitation.
    let named_limitations_from_derived_operand: Vec<TypeScriptNamedLimitation> =
        derived_boundary_operand_limitation(owner, &predicate_boundary)
            .into_iter()
            .collect();
    let operands_kept_for_boundary = match &predicate_boundary {
        TsPredicateBoundary::Parsed { left, right, .. } => {
            predicate_operands_kept_above_change(strictness.as_ref(), owner, line, left, right)
        }
        _ => true,
    };
    let row_activation = |candidate: &TypeScriptRelatedCandidate<'_>,
                          boundary_fact: Option<&TypeScriptBoundaryFact>| {
        let context = TsBoundaryRowContext {
            boundary: &predicate_boundary,
            boundary_fact,
            line_text: boundary_text,
            source_line: line_text,
            owner,
            sibling_tests: all_tests,
            alias_map,
            workspace_root,
            pin_facts: Some(&pin_facts),
            equality_negation: boundary_is_equality_negation,
            reexport_index: Some(reexport_index),
            witness_literals,
            operator_differs,
            only_new_returns: runs_decide.then_some(&returns_expected),
            returns_expected: boundary_checks,
            strictness: strictness.as_ref(),
            changed_line: line,
        };
        ts_predicate_boundary_row_activation(&context, candidate)
    };
    for (index, row) in row_evidence.iter_mut().enumerate() {
        if predicate_guard.is_some() {
            // #21930 already tied each row to the asserted return pair.
            continue;
        }
        row.activation = if matches!(predicate_boundary, TsPredicateBoundary::Parsed { .. })
            && argument_witnesses.rows.get(index) == Some(&true)
            && operands_kept_for_boundary
        {
            TypeScriptPredicateActivation::Witnessed
        } else {
            row_activation(&row.candidate, None)
        };
    }
    let mut boundary_fact: Option<Option<TypeScriptBoundaryFact>> = None;
    // Only an unresolved row on a plain owner call path can change with the
    // fact; heuristic, receiver and module-entry rows never read it.
    let fact_can_change_a_row = matches!(predicate_boundary, TsPredicateBoundary::Parsed { .. })
        && row_evidence.iter().any(|row| {
            row.activation == TypeScriptPredicateActivation::Unresolved
                && matches!(
                    row.candidate.relation,
                    TypeScriptRelationKind::DirectOwnerCall
                        | TypeScriptRelationKind::ImportAliasOwnerCall
                        | TypeScriptRelationKind::ImportedOwnerCall
                )
        });
    if fact_can_change_a_row {
        // The fact path keeps the full changed source line: its whole-side
        // and verbatim-line module gates (boundary_input.rs) read statement
        // context and line identity the narrowed label text does not carry,
        // so narrowed label text here would make every boundary-input and
        // parameters fact inert on compound lines (#10399 sweep review).
        let fact = adjust_fact(ts_boundary_fact_for_change(
            &boundary_shape,
            line,
            line_text,
            owner,
            workspace_root,
        ));
        if let Some(fact) = &fact {
            for row in &mut row_evidence {
                if row.activation == TypeScriptPredicateActivation::Unresolved {
                    row.activation = row_activation(&row.candidate, Some(fact));
                }
            }
        }
        boundary_fact = Some(fact);
    }
    let field_gap = if strong_oracle_present && let Some(reading) = &field {
        reading.apply(&mut row_evidence);
        reading.gap.as_ref()
    } else {
        None
    };
    let mut predicate_activations: Vec<_> = row_evidence.iter().map(|row| row.activation).collect();
    // #16325: a conditional that gains a comparison clause names no single
    // boundary, so an exact assertion whose literal call input the old and
    // new `return` evaluate differently is the witness instead. So it is for
    // a comparison of a computed value (`x + 1 >= 100`, #21469), which no
    // argument stands next to.
    let exact_return_observer = if strong_oracle_present
        && probe_shape.specific
        && boundary_shape.family == ProbeFamily::Predicate
        && !predicate_guard.is_some_and(|guard| guard.reflowed)
        && !ts_predicate_boundary_witnessed_by_rows(&predicate_boundary, &predicate_activations)
        && lookup_change.is_none()
    {
        ts_changed_return_observer_index(
            line,
            line_text,
            old_line_text,
            context.single_line_replacement,
            ChangedReturnScope {
                boundary_was_read: !matches!(predicate_boundary, TsPredicateBoundary::Unparsed),
                math_patched_elsewhere: context.math_patched_elsewhere,
            },
            owner,
            related_candidates,
            alias_map,
            workspace_root,
        )
        .or_else(|| {
            // The numeric guard reader already checked which assertions
            // can execute. A second reader must not re-credit a blocked row.
            if predicate_guard.is_some() {
                return None;
            }
            // An `if` in the place of another one changes a guard; it adds none.
            let module = context
                .changed_module
                .as_deref()
                .filter(|_| !old_line_text.is_some_and(super::added_guard_witness::opens_if))?;
            super::added_guard_witness::ts_added_guard_observer_index(
                module,
                line,
                line_text,
                owner,
                related_candidates,
                alias_map,
                workspace_root,
            )
        })
    } else {
        None
    };
    let exact_return_observer = exact_return_observer.or(guard_observer.map(|(index, _, _)| index));
    let boundary_witnessed = !strong_oracle_present
        || ts_predicate_boundary_witnessed_by_rows(&predicate_boundary, &predicate_activations)
        || exact_return_observer.is_some();
    // A failed check on this input does not establish that the test
    // needs another boundary input. Keep the repair open (#22431).
    let assertion_gap = refusal.get().filter(|_| !boundary_witnessed);
    // An off-boundary argument in the test does not establish a miss when
    // the owner may call itself with another input (#18223). Keep positive
    // witnesses and the row's existing unresolved activation. A function that
    // only stores itself on the object it returns calls nothing (#20486),
    // unless a related test reads that property back.
    let recursive_boundary_unresolved = !boundary_witnessed
        && matches!(predicate_boundary, TsPredicateBoundary::Parsed { .. })
        && owner
            .source_text
            .as_deref()
            .and_then(mock_payload_guard::masked_owner_body)
            .is_some_and(|body| boundary_selection::names_itself(&body, &owner.name))
        && !boundary_selection::stored_self_reference_keys(owner, &owner.name).is_some_and(
            |keys| {
                related_candidates.iter().all(|candidate| {
                    !boundary_selection::test_reads_stored_reference(
                        &candidate.test.body_text,
                        &keys,
                        &owner.name,
                    )
                })
            },
        );
    // RIPR-SPEC-0254 rule 2: some strong assertion calls the owner with a
    // changed key.
    let lookup_witnessed = lookup_change.as_ref().is_none_or(|change| {
        ts_lookup_table_witnessed(change, owner, related_candidates, alias_map, workspace_root)
    });
    // #15306: a changed literal return of one arm of a literal-return lookup
    // is seen only by an assertion that expects that arm's old result.
    // Only a lone one-for-one line replacement: another changed line could
    // change another arm's result or pair this line with the wrong old text.
    let literal_arm_unpinned = (strong_oracle_present && context.single_line_replacement)
        .then(|| literal_arm_return(owner, line, line_text, old_line_text))
        .flatten()
        .and_then(|change| {
            match ts_literal_arm_witness(
                &change,
                owner,
                related_candidates,
                alias_map,
                workspace_root,
            ) {
                LiteralArmWitness::Unpinned(expected) => Some((change, expected)),
                LiteralArmWitness::Kept => None,
            }
        });
    // #17759 / #17784 / #16969 / #17985: a conditional collapsed to one arm,
    // a dropped or added additive term and a dropped or added `&&` / `||`
    // operand are left to their own post-ladder rules. Each withdraws the
    // same credit (only a call that enters the removed arm, gives the term a
    // non-zero or non-empty value, or makes the operand decide the result is
    // a witness) and names the input to add. Rule 18 would withdraw first
    // with the generic note.
    let shape_has_its_own_rule = old_line_text.is_some_and(|old| {
        ts_collapsed_ternary(old, line_text).is_some()
            || ts_dropped_additive_term(old, line_text).is_some()
            || ts_dropped_boolean_operand(old, line_text).is_some()
    });
    // #18936: a return replaced by a literal every related assertion on the
    // owner already expects; an assertion that held before holds after.
    let return_pin_applies = strong_oracle_present
        && context.single_line_replacement
        && !context.cross_module_fan_in_limited
        && pin_facts.is_empty()
        && lookup_change.is_none();
    // #22621: a tested input on which only the new version returns the value.
    let added_operand_seen = strong_oracle_present
        && context.single_line_replacement
        && old_line_text.is_some_and(|old| {
            added_operand::ts_added_operand_is_seen(
                (old, line_text),
                owner,
                related_candidates,
                alias_map,
                workspace_root,
                &returns_expected,
            )
        });
    let already_expected = |change: &ReturnedLiteralPin| {
        !added_operand_seen
            && ts_returned_literal_already_expected(
                change,
                owner,
                related_candidates,
                sources.filter(|_| context.collection_member_scan.workspace_read_complete),
                &context.changed_paths,
                alias_map,
                workspace_root,
            )
    };
    let returned_literal_expected = return_pin_applies
        .then(|| returned_literal_pin(owner, line, line_text, old_line_text))
        .flatten()
        .filter(already_expected);
    // Aligned edits of other owners in the file do not change what this one
    // returns, so one replacement in the owner is enough.
    let body_free_members = (strong_oracle_present
        && (context.single_line_replacement || context.single_owner_replacement)
        && !context.cross_module_fan_in_limited
        && context.collection_member_scan.workspace_read_complete
        && matches!(
            owner.owner_kind,
            OwnerKind::Function | OwnerKind::ArrowFunction | OwnerKind::ModuleFunction
        )
        && line
            .checked_sub(owner.source_start_line())
            .zip(owner.source_text.as_deref())
            .zip(old_line_text)
            .is_some_and(|((changed, source), old)| {
                super::response_body_guard::only_the_response_body_changed(
                    &owner.file,
                    source,
                    changed,
                    line_text,
                    old,
                )
            }))
    .then(|| {
        super::response_body_guard::only_body_free_members_read(
            owner,
            related_candidates,
            sources?,
            alias_map,
            workspace_root?,
        )
    })
    .flatten();
    let returned_expression_unexercised = strong_oracle_present
        && !shape_has_its_own_rule
        && ts_returned_expression_unexercised(
            line,
            line_text,
            old_line_text,
            owner,
            related_candidates,
            all_tests,
            alias_map,
            workspace_root,
            !pin_facts.is_empty() || lookup_change.is_some(),
            context.single_line_replacement,
        )
        // #22003: another test may notice the edit in a way ripr did not
        // judge. Beside a tested caller the reading is unknown (#21048), and
        // this rule has to speak first for that one to be asked.
        && !(!context.cross_module_fan_in_limited
            && context
                .tested_callers
                .of(owner, workspace_root, reexport_index, alias_map)
                .is_empty())
            .then_some(sources)
            .flatten()
            .is_some_and(|sources| {
            unseen_change::ts_another_use_may_notice(
                owner,
                related_candidates,
                sources,
                alias_map,
            )
        });
    // #20317: the owner call returns another value after the edit, but every
    // strong assertion reads it through a part read, a rounding or a clamp
    // that gives the same value on both versions.
    let projected_read_hides_change = strong_oracle_present
        && !returned_expression_unexercised
        && !shape_has_its_own_rule
        && projected_read::ts_projected_read_hides_change(
            line,
            line_text,
            old_line_text,
            owner,
            related_candidates,
            sources.filter(|_| context.collection_member_scan.workspace_read_complete),
            alias_map,
            workspace_root,
            !pin_facts.is_empty() || lookup_change.is_some(),
        );
    // #18978: past the boundary readers above, a changed constant's label
    // and missing-discriminator readers name the discriminating comparison
    // (or none), not the edited line's own comparison.
    let boundary_text = label_text;
    // #17554: a changed field of a literal handed to a call outside the
    // workspace (`fetch(url, { headers })`) goes to that callee, not into the
    // owner's return; an exact assertion on the return does not observe it.
    let call_argument_callee =
        if strong_oracle_present && probe_shape.family == ProbeFamily::FieldConstruction {
            sources
                .and_then(|sources| sources.get(file))
                .and_then(|source| {
                    super::call_argument_field::changed_field_call_callee(file, source, line)
                })
        } else {
            None
        };
    let call_argument_field_unobserved = call_argument_callee.as_deref().is_some_and(|callee| {
        // A related `toHaveBeenCalledWith` on that callee's mock whose
        // literal arguments spell the changed property with its new value
        // observes the argument itself.
        !old_line_text.is_some_and(|old_line_text| {
            related_candidates.iter().any(|candidate| {
                super::call_argument_field::called_with_spells_changed_property(
                    &candidate.test.body_text,
                    callee,
                    old_line_text,
                    line_text,
                )
            })
        })
    });
    // #22525: a changed argument of a mocked call ends at the mock when the
    // mock gives the same value for any argument.
    let mocked_member = (strong_oracle_present && !call_argument_field_unobserved)
        .then(|| {
            mocked_call_argument::ts_mocked_call_hides_argument(
                file,
                line,
                old_line_text,
                owner,
                related_candidates,
                sources,
            )
        })
        .flatten();
    let unmatched_offset = if strong_oracle_present
        && context.single_line_replacement
        && matches!(probe_shape.family, ProbeFamily::ReturnValue)
        && pin_facts.is_empty()
        && !returned_expression_unexercised
    {
        ts_unmatched_offset_pin(
            line,
            line_text,
            old_line_text,
            owner,
            related_candidates,
            alias_map,
            workspace_root,
        )
    } else {
        None
    };
    // #15285: a change that only differs for a named input class is not
    // observed unless a related call supplies that class.
    let new_default_seen = related_candidates.iter().any(|candidate| {
        candidate.relation.uses_oracle() && mock_facts.sees_new_default_in(candidate.test)
    });
    let unwitnessed_input_class =
        if strong_oracle_present && !new_default_seen && !added_operand_seen {
            ts_unwitnessed_input_class_change(
                old_line_text,
                line_text,
                owner,
                related_candidates,
                alias_map,
                workspace_root,
            )
        } else {
            None
        };
    // #17555: a changed write to a parameter's field that the owner's return
    // never carries (`cart.dirty = true;` before `return cart.items.length`)
    // is not observed by assertions that only read the owner's result.
    let assigned_field_unreturned = (strong_oracle_present
        && probe_shape.family == ProbeFamily::FieldConstruction)
        .then(|| {
            super::assigned_field_return::assigned_parameter_field_unreturned(
                owner, line, line_text,
            )
        })
        .flatten()
        .filter(|_| {
            super::assigned_field_return::strong_assertions_observe_only_owner_calls(
                owner,
                related_candidates,
            )
        });
    let observation_confirmed = strong_oracle_present
        && boundary_witnessed
        && lookup_witnessed
        && literal_arm_unpinned.is_none()
        && assigned_field_unreturned.is_none()
        && unmatched_offset.is_none()
        && !returned_expression_unexercised
        && !projected_read_hides_change
        && !call_argument_field_unobserved
        && unwitnessed_input_class.is_none()
        && mocked_member.is_none()
        && (field_update_witnessed
            || message_witnessed
            || separating_observer.is_some()
            || ts_changed_value_is_observed(
                &probe_shape,
                line_text,
                owner,
                related_candidates,
                alias_map,
                workspace_root,
                CreditFacts {
                    mock_facts: &mock_facts,
                    pin_facts: &pin_facts,
                    push_facts: &push_facts,
                    returned_array_pins: &returned_array_pins,
                    old_line_text,
                    changed_field: changed_field.as_ref(),
                    changed_fields: changed_fields.as_deref().unwrap_or(&[]),
                    unchanged_shorthand,
                    changed_return: changed_return.as_ref(),
                    key_change: key_change.as_ref(),
                    constant_key: constant_key.as_ref(),
                },
            ));

    // #18936, #20427, #20428, #20429: the last question for a credited
    // finding. Both versions of a small function are run on the inputs the
    // strong assertions write; the same value everywhere is a change none
    // sees.
    // The callers are looked up only when a rule asks, after everything
    // cheaper: reading each test of each caller is the costly part (#22007).
    let tested_callers = || {
        context
            .tested_callers
            .of(owner, workspace_root, reexport_index, alias_map)
    };
    let callers_may_notice = || context.cross_module_fan_in_limited || !tested_callers().is_empty();
    let unseen_by_tested_inputs = || {
        (context.single_line_replacement && pin_facts.is_empty() && lookup_change.is_none())
            .then(|| {
                unseen_change::ts_change_unseen_by_tested_inputs(
                    &replaced_line,
                    owner,
                    related_candidates,
                    // #22003: a test that may run the owner another way ends
                    // this reading, but beside a tested caller the answer is
                    // unknown either way (#21048).
                    (!callers_may_notice()).then_some(sources).flatten(),
                    alias_map,
                    workspace_root,
                )
            })
            .flatten()
    };

    let spread_limitation = if !boundary_witnessed
        && let TsPredicateBoundary::Parsed { left, right, .. } = &predicate_boundary
        && related_candidates
            .iter()
            .zip(&predicate_activations)
            .any(|(candidate, activation)| {
                *activation == TypeScriptPredicateActivation::Unresolved
                    && ts_observes_leading_spread_call(candidate, owner, alias_map, workspace_root)
            }) {
        Some(format!(
            "A strong assertion observes a call to `{}` with spread arguments. ripr cannot determine whether those inputs exercise the changed predicate boundary `{left} == {right}`.",
            owner.name
        ))
    } else {
        None
    };

    // #17558: computed once, so the #18359 arm below can tell which
    // empty-relation unknown fired.
    let side_effect_module_load = if related.is_empty() {
        super::module_load_reach::test_loading_owner_module(
            owner,
            all_tests,
            alias_map,
            workspace_root,
        )
    } else {
        None
    };
    let mut alias_gap_ladder_arm = false;
    let mut callback_runner_unknown = false;
    // #19531: the generic "strong oracle, cannot tie it" limitation, kept only
    // when no change-specific limitation named a concrete reason.
    let mut generic_boundary_limitation: Option<String> = None;
    // The same limitation, or the one that names a boundary.
    let mut plain_boundary_limitation: Option<String> = None;
    let (class, reach_state, observe_state, discriminate_state, missing) = if related.is_empty()
        && is_private_member_owner(owner)
    {
        // #10440: a `#private` member cannot be named by a test, so an empty
        // relation set says nothing about whether a public caller reaches it.
        // Unknown, not the confident negative `no_static_path` would be.
        (
            ExposureClass::StaticUnknown,
            StageState::Unknown,
            StageState::Unknown,
            StageState::Unknown,
            vec![format!(
                "`{}` is a `#private` class member, so no test can call it by name; whether a test reaches it through a public method of the class is not established either way.",
                owner.name
            )],
        )
    } else if related.is_empty()
        && let Some(site) = context.named_object_sites.first()
    {
        (
            ExposureClass::StaticUnknown,
            StageState::Unknown,
            StageState::Unknown,
            StageState::Unknown,
            vec![site.description(&owner.name)],
        )
    } else if related.is_empty() && context.cross_module_fan_in_limited {
        // #13592: more than `MAX_CROSS_MODULE_ENTRIES` exports of other
        // modules call the owner and none was followed, so an empty relation
        // set says nothing about whether a test reaches it through one of
        // them. Unknown, not the confident negative `no_static_path` would be.
        (
            ExposureClass::StaticUnknown,
            StageState::Unknown,
            StageState::Unknown,
            StageState::Unknown,
            {
                let mut missing = vec![cross_module_fan_in_limit_missing(owner)];
                // #4550: an unresolved alias on the owner's own import still
                // names its specific cause, after the limit.
                if let Some(gap) = &alias_gap {
                    missing.push(gap.no_static_path_missing(&owner.name));
                }
                missing
            },
        )
    } else if related.is_empty()
        && let Some((loader, spelling)) = &side_effect_module_load
    {
        // #17558: a test loads the module of this module-scope value for its
        // side effect, which runs the changed initializer; that run is not
        // traced, so the empty relation set is not a confident negative.
        (
            ExposureClass::StaticUnknown,
            StageState::Unknown,
            StageState::Unknown,
            StageState::Unknown,
            vec![super::module_load_reach::module_load_missing(
                owner, loader, spelling,
            )],
        )
    } else if related.is_empty()
        && let Some(reach) = &context.untraced_reach
    {
        // #18359, #20700: a test loads modules by a computed path, or loads a
        // component file ripr does not read, and a module on that route
        // imports the owner. An empty relation set says nothing about whether
        // that test reaches it. Unknown, not the confident negative
        // `no_static_path` would be.
        (
            ExposureClass::StaticUnknown,
            StageState::Unknown,
            StageState::Unknown,
            StageState::Unknown,
            vec![reach.missing().to_string()],
        )
    } else if related.is_empty()
        && alias_gap.is_none()
        && let Some(reach) = &context.caller_reach
    {
        // #21293: a test uses something whose code leads to the owner. Which
        // calls run is not followed, so this is unknown, not "no test found".
        (
            ExposureClass::StaticUnknown,
            StageState::Unknown,
            StageState::Unknown,
            StageState::Unknown,
            vec![caller_reach_missing(owner, reach)],
        )
    } else if related.is_empty() && context.unrecognized_runner.is_some() {
        // #16962: the manifest declares a test runner ripr does not
        // recognise, so an empty relation set may only mean its tests were
        // not read. Unknown, not the confident negative `no_static_path` would be.
        (
            ExposureClass::StaticUnknown,
            StageState::Unknown,
            StageState::Unknown,
            StageState::Unknown,
            context
                .unrecognized_runner
                .iter()
                .map(|runner| unrecognized_runner_missing(owner, runner))
                .collect(),
        )
    } else if related.is_empty() {
        if let Some(gap) = alias_gap.as_ref() {
            alias_gap_ladder_arm = true;
            // #16971: a named `typescript_path_alias_unresolved` gap already
            // says the import plausibly targets the owner but could not be
            // resolved; that is unmodeled reach, not a confident absence of tests.
            (
                ExposureClass::StaticUnknown,
                StageState::Unknown,
                StageState::Unknown,
                StageState::Unknown,
                vec![gap.no_static_path_missing(&owner.name)],
            )
        } else {
            (
                ExposureClass::NoStaticPath,
                StageState::No,
                StageState::No,
                StageState::No,
                vec![match (&context.skipped_call, untied_build_output) {
                    (Some(call), _) => skipped_call_missing(owner, call),
                    (None, Some(untied)) if untied.likely => untied.missing.clone(),
                    (None, Some(untied)) => {
                        format!("{} {}", no_static_path_missing(owner), untied.missing)
                    }
                    (None, None) => no_static_path_missing(owner),
                }],
            )
        }
    } else if unresolved_default_object {
        (
            ExposureClass::StaticUnknown,
            StageState::Unknown,
            StageState::Unknown,
            StageState::Unknown,
            vec![format!(
                "The related test calls an exported property bound to `{}`. Other uses of the object leave the called implementation unresolved.",
                owner.name
            )],
        )
    } else if !has_oracle_eligible_relation {
        (
            ExposureClass::WeaklyExposed,
            StageState::Weak,
            StageState::Weak,
            StageState::Weak,
            vec![if owner.owner_kind == OwnerKind::Component {
                format!(
                    "Only heuristic TypeScript test links were found for the component `{}`; verify the suggested test location or render `<{} .../>` in a Jest/Vitest test with an exact-value assertion on the rendered output.",
                    owner.name, owner.name
                )
            } else if let Some(limitation) = workspace_root.and_then(|root| {
                // #15342: a linked test does call the owner; its import lands
                // on build output, so direct-call advice would be wrong. Only
                // the linked tests are read: another test's stale specifier
                // does not explain this link.
                build_output_import_limitation(
                    owner,
                    related_candidates.iter().map(|candidate| candidate.test),
                    root,
                    alias_map,
                )
            }) {
                format!(
                    "Only heuristic TypeScript test links were found for `{}`: {}. A test that imports the tracked source file directly would let ripr relate it.",
                    owner.name, limitation.why_not_actionable
                )
            } else {
                format!(
                    "Only heuristic TypeScript test links were found for `{}`; verify the suggested test location or add a direct Jest/Vitest owner call with an exact-value assertion.",
                    owner.name
                )
            }],
        )
    } else if only_conditionally_registered_tests(related_candidates) {
        // #10438: every oracle-eligible related test is registered under a
        // condition static analysis cannot evaluate, so whether any of them
        // runs, and whether its oracle discriminates, is not established.
        // Unknown, not an actionable gap: a guarded test that does run may
        // pin the change (the `ts-trap-platform-matched` control).
        (
            ExposureClass::StaticUnknown,
            StageState::Yes,
            StageState::Unknown,
            StageState::Unknown,
            vec![format!(
                "Related tests reach `{}` only through a registration under a condition static analysis cannot evaluate (a platform or environment guard); whether they run, and what they assert, is not established either way.",
                owner.name
            )],
        )
    } else if reach_only_through_module_entry {
        // An exact oracle on a same-module entry cannot say whether the
        // entry's own code carries the owner's effect to the assertion, so
        // "no discriminator" is not established: unknown, not a gap
        // (RIPR-SPEC-0027). A weak oracle stays `weakly_exposed`: its
        // missing stronger assertion is actionable on any reach.
        // The strong oracle must observe a computed value: a constant exact
        // assertion in the same test says nothing about the entry's result.
        let entry_oracle_is_strong = (strongest_strength >= OracleStrength::Strong.rank()
            && ts_entry_result_is_asserted(related_candidates))
            || reach_only_through_cross_module_entry
            || reach_only_through_opaque_entry;
        let (class, observe, discriminate) = if entry_oracle_is_strong {
            (
                ExposureClass::StaticUnknown,
                StageState::Unknown,
                StageState::Unknown,
            )
        } else {
            (
                ExposureClass::WeaklyExposed,
                StageState::Weak,
                StageState::Weak,
            )
        };
        (
            class,
            StageState::Yes,
            observe,
            discriminate,
            vec![module_entry_reach_summary(
                owner,
                related_candidates,
                reexport_index,
                alias_map,
                workspace_root,
                entry_oracle_is_strong,
                // #18940: a member of a lookup collection that no other
                // indexed source spells is the input to add.
                &sources
                    .map(|sources| {
                        ts_unmentioned_collection_members(
                            owner,
                            line,
                            line_text,
                            old_line_text,
                            sources,
                            &context.collection_member_scan,
                        )
                    })
                    .unwrap_or_default(),
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank() && observation_confirmed {
        (
            ExposureClass::Exposed,
            StageState::Yes,
            StageState::Yes,
            StageState::Yes,
            vec![format!(
                // #7752: the article follows the oracle-kind label ("an `exact_value`").
                "Related test reaches `{}` with {} `{}` oracle. Static evidence suggests the changed behavior is observed under an exact-value or exact-error-variant check.",
                owner.name,
                crate::domain::indefinite_article(strongest_kind.as_str()),
                strongest_kind.as_str()
            )],
        )
    } else if argument_witnesses.unconfirmed_callback.is_some() && static_limit.is_none() {
        // #21728: a matching capture already checks this input. Its
        // execution is uncertain, just as for a conditional registration.
        callback_runner_unknown = true;
        (
            ExposureClass::StaticUnknown,
            StageState::Yes,
            StageState::Unknown,
            StageState::Unknown,
            vec![format!(
                "A test checks the callback value from `{}` at the changed boundary, but RIPR cannot confirm that the test command runs that assertion.",
                owner.name
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank() {
        // Strong oracle exists but observation guard failed: downgrade to
        // WeaklyExposed with a named limitation (RIPR-SPEC-0098), or the
        // predicate boundary is not witnessed (RIPR-SPEC-0027).
        let named_limitation = if let Some(change) = &unwitnessed_input_class {
            change.limitation(&owner.name)
        } else if let Some(change) = lookup_change.as_ref().filter(|_| !lookup_witnessed) {
            format!(
                "The change to `{}` only moves the lookup-table value for {}, and no strong assertion calls `{}` with a changed key; an exact assertion on another key passes on both versions. Add a case that looks up a changed key.",
                owner.name,
                change
                    .changed_keys
                    .iter()
                    .map(|key| format!("`{key}`"))
                    .collect::<Vec<_>>()
                    .join(", "),
                owner.name
            )
        } else if let Some(reason) = &unmatched_offset {
            reason.clone()
        } else if let Some((change, expected)) = &literal_arm_unpinned {
            format!(
                "{} Add a case whose input reaches that arm and expects `{}`.",
                ts_literal_arm_unpinned_line(&owner.name, change, expected),
                change.old_text
            )
        } else if let Some(member) = &mocked_member {
            format!(
                "The change to `{}` is part of an argument of `{member}(..)`, and the related tests give `{member}` a value that does not depend on its arguments, so an exact assertion on the result passes on both versions. Assert the argument the mock receives, for example with `toHaveBeenCalledWith`.",
                owner.name
            )
        } else if let Some((parameter, field)) = &assigned_field_unreturned {
            format!(
                "The change writes `{parameter}.{field}`, which `{}` does not return; every related assertion checks only the returned value, so it passes on both versions. Assert `{parameter}.{field}` on the object the test passes in.",
                owner.name
            )
        } else if let Some(change) = &returned_literal_expected {
            ts_returned_literal_already_expected_missing(&owner.name, change)
        } else if returned_expression_unexercised {
            // RIPR-SPEC-0246 rule 11: when the same-outcome inputs are a
            // ternary comparison edit every observed call proves with a
            // literal, the limitation names the condition and a differing
            // value; any unreadable piece keeps the generic note.
            old_line_text
                .and_then(|old| {
                    ts_unexercised_comparison_limitation(
                        old,
                        line_text,
                        owner,
                        related_candidates,
                        all_tests,
                        alias_map,
                        workspace_root,
                    )
                })
                .unwrap_or_else(|| {
                    if returned_state_guard::ts_returned_state_operands(owner, line_text, old_line_text)
                        .is_some()
                    {
                        return format!(
                            "Every related assertion calls `{}` with literal inputs on which the old and the changed state update add the same amount; an exact assertion on those inputs passes on both versions. Add an input on which the two updates differ.",
                            owner.name
                        );
                    }
                    format!(
                        "Every related assertion calls `{}` with literal inputs on which the old and the changed returned expression evaluate to the same value; the changed arm or bound is not exercised, so an exact assertion on those inputs passes on both versions. Add an input that reaches the changed arm.",
                        owner.name
                    )
                })
        } else if call_argument_field_unobserved {
            format!(
                "The changed field is part of an argument passed to a call outside the project, not part of what `{}` returns; an exact assertion on its result passes on both versions when that call is stubbed. Assert the argument the call receives, for example with `toHaveBeenCalledWith`.",
                owner.name
            )
        } else if projected_read_hides_change {
            format!(
                "Every related assertion reads the result of `{}` through a part read, a rounding or a clamp that gives the same value for the old and the changed code on its literal inputs, so it passes on both versions. Assert the whole returned value, or use an input on which the read part differs.",
                owner.name
            )
        } else if let Some(gap) = field_gap {
            gap.reason.clone()
        } else if let Some(reason) = assertion_gap {
            reason.to_string()
        } else if recursive_boundary_unresolved {
            format!(
                "The body of `{}` refers to its own name. A recursive call can reach the changed comparison with a different input, so the test's written arguments do not establish a missing boundary case.",
                owner.name
            )
        } else if let Some(old) = old_line_text
            && let Some(dropped) = ts_dropped_boolean_operand(old, line_text)
        {
            dropped.limitation(&owner.name)
        } else if !boundary_witnessed
            && let Some(guard) = predicate_guard
            && guard.example.is_some()
        {
            if guard.reflowed {
                format!(
                    "No exact assertion on `{}` is shown to distinguish the two conditions. For example, `{}` gives different results.",
                    owner.name,
                    guard.label()
                )
            } else {
                format!(
                    "No exact assertion on `{}` is shown to separate the added guard from the previous return. For example, `{}` enters the guard and gives different results.",
                    owner.name,
                    guard.label()
                )
            }
        } else if boundary_witnessed {
            ts_observation_guard_limitation(
                &probe_shape,
                boundary_text,
                changed_field.as_ref(),
                related_candidates,
            )
        } else if boundary_on_local.is_none()
            && let Some(limitation) = &spread_limitation
        {
            limitation.clone()
        } else {
            let limitation = match &boundary_on_local {
                Some(comparison) => comparison.limitation(&owner.name),
                None => {
                    ts_predicate_boundary_limitation(&boundary_shape, boundary_text, &owner.name)
                }
            };
            // Only the two readings that name no comparable boundary; one
            // that names the boundary input a test lacks is a concrete gap.
            plain_boundary_limitation = Some(limitation.clone());
            if !probe_shape.specific || typescript_boundary_discriminator(boundary_text).is_none() {
                generic_boundary_limitation = Some(limitation.clone());
            }
            limitation
        };
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Weak,
            StageState::Weak,
            vec![named_limitation],
        )
    } else if unresolved_assertions_only(related_candidates, &owner.name) {
        // Every oracle-eligible test holds assertion-like code the extractor
        // could not resolve, so "no discriminator" is not established. Say
        // unknown, not an actionable gap (RIPR-SPEC-0246 examples 7 and 9).
        (
            ExposureClass::StaticUnknown,
            StageState::Yes,
            StageState::Unknown,
            StageState::Unknown,
            vec![format!(
                "Related tests reach `{}` but hold assertion-like code the TypeScript extractor could not resolve (a `.then` with a rejection handler or an async `forEach` callback); whether a test checks the changed behavior is not established either way.",
                owner.name
            )],
        )
    } else {
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Weak,
            StageState::Weak,
            vec![if let Some(expected) = closure_count {
                let times = if expected == 1 { "once" } else { "twice" };
                format!(
                    "Call the same function returned by `{}` twice and check that its callback ran {times}.",
                    owner.name
                )
            } else if push_raw_eligible {
                push_facts.wording(related_candidates).missing.to_string()
            } else if let Some(summary) = super::oracle::cleanup_missing_summary(
                &owner.name,
                &strongest_kind,
                &probe_shape.family,
                mock_payload_oracle.as_deref(),
                [Some(line_text), old_line_text],
                related_candidates,
            ) {
                summary
            } else {
                weak_oracle_missing_summary(
                    &owner.name,
                    &strongest_kind,
                    &probe_shape.family,
                    mock_payload_oracle.as_deref(),
                    related_candidates
                        .iter()
                        .flat_map(|candidate| &candidate.test.assertions)
                        .all(super::oracle::assertion_is_jest_matcher_form),
                    error_payload_callback_mismatch,
                    matches!(probe_shape.family, ProbeFamily::ErrorPath)
                        .then(|| super::oracle::throws_advice::may_handle_failure(owner, line)),
                )
            }],
        )
    };
    // Post-ladder rules re-read the ladder verdict and may rewrite it; a
    // later rule joins `ts_apply_post_ladder_rules`, not this tuple (#7365).
    let mut verdict = TsLadderVerdict {
        class,
        observe_state,
        discriminate_state,
        missing,
        next_step: None,
        input_not_shown: false,
    };
    let ladder_exposed = matches!(verdict.class, ExposureClass::Exposed);
    // Only the module-entry and unresolved-callback arms yield `static_unknown`
    // before the post-ladder rules; any later one is the rule 8 mock cause.
    let ladder_entry_unknown =
        matches!(verdict.class, ExposureClass::StaticUnknown) && reach_only_through_module_entry;
    // #16971: only the dedicated empty-reach alias-gap ladder arm may name the
    // alias advisory; other `static_unknown` arms (named-object, fan-in, …)
    // keep their own causes.
    let alias_gap_unknown =
        matches!(verdict.class, ExposureClass::StaticUnknown) && alias_gap_ladder_arm;
    let ladder_unresolved_unknown = matches!(verdict.class, ExposureClass::StaticUnknown)
        && !ladder_entry_unknown
        && !alias_gap_unknown;
    // Same unknown arm, different cause: the registration, not an assertion
    // callback, is what static analysis cannot resolve (#10438, #10501).
    let private_member_unknown = ladder_unresolved_unknown && is_private_member_owner(owner);
    let named_object_site = context
        .named_object_sites
        .first()
        .filter(|_| ladder_unresolved_unknown && !private_member_unknown && related.is_empty());
    // #13592: another empty relation whose reach is unresolved.
    let fan_in_limited_unknown = ladder_unresolved_unknown
        && !private_member_unknown
        && related.is_empty()
        && context.cross_module_fan_in_limited;
    // #18359, #20700: the untraced-reach arm, an empty-relation unknown too.
    let untraced_reach = context.untraced_reach.as_ref().filter(|_| {
        ladder_unresolved_unknown
            && !private_member_unknown
            && named_object_site.is_none()
            && !fan_in_limited_unknown
            && side_effect_module_load.is_none()
            && related.is_empty()
    });
    // #21293: the arm for a test that uses a caller of the owner.
    let caller_reach_unknown = ladder_unresolved_unknown
        && !private_member_unknown
        && named_object_site.is_none()
        && !fan_in_limited_unknown
        && side_effect_module_load.is_none()
        && untraced_reach.is_none()
        && related.is_empty()
        && alias_gap.is_none()
        && context.caller_reach.is_some();
    let called_as_setup = context
        .caller_reach
        .as_ref()
        .is_some_and(|reach| reach.setup);
    // #16962: the unrecognised-runner arm, the last empty-relation unknown.
    let unrecognized_runner_unknown = ladder_unresolved_unknown
        && !private_member_unknown
        && named_object_site.is_none()
        && !fan_in_limited_unknown
        && side_effect_module_load.is_none()
        && untraced_reach.is_none()
        && !caller_reach_unknown
        && related.is_empty()
        && context.unrecognized_runner.is_some();
    let conditional_registration_unknown = ladder_unresolved_unknown
        && !private_member_unknown
        && !fan_in_limited_unknown
        && untraced_reach.is_none()
        && !caller_reach_unknown
        && !unrecognized_runner_unknown
        && only_conditionally_registered_tests(related_candidates);
    let post_ladder_context = TsPostLadderContext {
        versions_separated: separating_observer.is_some(),
        single_line_replacement: context.single_line_replacement,
        owner_is_new: matches!(context.old_owner, super::old_owner::OldOwner::Absent),
        single_owner_replacement: context.single_owner_replacement,
        all_tests,
        line,
        probe_shape: &probe_shape,
        line_text,
        old_line_text,
        owner,
        candidates: related_candidates,
        ladder: Rule8LadderFacts {
            boundary: &predicate_boundary,
            activations: &predicate_activations,
            error_facts: &error_facts,
            mock_facts: &mock_facts,
            pin_facts: &pin_facts,
            push_facts: &push_facts,
            returned_array_pins: &returned_array_pins,
            old_line_text,
            changed_field: changed_field.as_ref(),
            changed_fields: changed_fields.as_deref().unwrap_or(&[]),
            unchanged_shorthand,
            changed_return: changed_return.as_ref(),
            key_change: key_change.as_ref(),
            constant_key: constant_key.as_ref(),
        },
        mock_paths: &context.mock_paths,
        reexport_index,
        alias_map,
        new_default_seen,
        workspace_root,
        handwritten_files: &context.handwritten_files,
        body_free_members: body_free_members.as_deref(),
        ref_write: context.ref_write.as_ref(),
        sources_for_other_uses: OtherUseSources {
            sources,
            callers_may_notice: &callers_may_notice,
        },
    };
    ts_apply_post_ladder_rules(&mut verdict, &mut static_limit, &post_ladder_context);
    // #20492 (RIPR-SPEC-0243, #19460): a prototype write in the owner's file
    // may replace the body a related call runs. The tests stay listed and no
    // credit is given: whether they run the changed body is unknown.
    let prototype_written_unknown = owner.method_kind == TypeScriptMethodKind::PrototypeWritten
        && !related_candidates.is_empty();
    if prototype_written_unknown {
        verdict.class = ExposureClass::StaticUnknown;
        verdict.observe_state = StageState::Unknown;
        verdict.discriminate_state = StageState::Unknown;
        verdict.missing = vec![no_static_path_missing(owner)];
        verdict.input_not_shown = true;
    }
    // #21282: after every rule that names a shape of its own.
    let never_reached = (returned_literal_expected.is_none()
        && matches!(verdict.class, ExposureClass::Exposed))
    .then(|| {
        never_reached::ts_line_never_reached(
            &never_reached::ChangedAt {
                line,
                text: line_text,
                changed: &context.changed_lines,
            },
            owner,
            related_candidates,
            // A file nobody read may call the owner past the exit.
            sources.filter(|_| context.collection_member_scan.workspace_read_complete)?,
            alias_map,
            workspace_root?,
        )
    })
    .flatten();
    let line_unreached = never_reached.is_some();
    if let Some(missing) = never_reached {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.observe_state = StageState::Weak;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![missing];
    }
    // #18936: every related assertion already expects the returned literal. A
    // rule above that names the exact input to add (a collapsed conditional, a
    // dropped operand, an unentered arm) keeps its own text, still without a
    // discriminator every assertion already checks.
    let still_exposed = matches!(verdict.class, ExposureClass::Exposed);
    let mut literal_already_expected = returned_literal_expected.is_some();
    let mut returned_literal_expected =
        returned_literal_expected.filter(|_| !ladder_exposed || still_exposed);
    // A changed clause of the returned condition is read last: only when no
    // other rule had anything to say about the line.
    if ladder_exposed && still_exposed && return_pin_applies && !literal_already_expected {
        returned_literal_expected = returned_clause_pin(owner, line, line_text, old_line_text)
            .filter(already_expected)
            // A worked-out result beats the assumption that the check passed
            // before the edit: this one tells the two versions apart.
            .filter(|_| {
                super::direct_comparison::witness(
                    owner,
                    line,
                    line_text,
                    old_line_text,
                    related_candidates,
                    &predicate_activations,
                    super::direct_comparison::Workspace {
                        root: workspace_root,
                        alias_map,
                    },
                )
                .is_none()
            });
        literal_already_expected = returned_literal_expected.is_some();
    }
    if ladder_exposed && let Some(change) = &returned_literal_expected {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.observe_state = StageState::Weak;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![ts_returned_literal_already_expected_missing(
            &owner.name,
            change,
        )];
    }
    // The rules above judge the tests that call the owner. A test of one of
    // its callers can notice the edit all the same (`g` returns `f(n) + 1`),
    // and that reach reads unknown, as it does when it is the only one.
    // A constant has readers, not callers: the test that pins its new value
    // keeps the remedy that names it.
    let is_constant = matches!(owner.owner_kind, OwnerKind::ModuleFunction)
        && super::probe_shape::module_scalar_constant_literal(line_text).is_some();
    let callers_are_tested = || {
        static_limit.is_none()
            && !is_constant
            && (context.cross_module_fan_in_limited || !tested_callers().is_empty())
    };
    let mut tested_caller_unknown = matches!(verdict.class, ExposureClass::WeaklyExposed)
        && (ladder_exposed || returned_expression_unexercised || literal_already_expected)
        && callers_are_tested();
    if tested_caller_unknown {
        verdict.class = ExposureClass::StaticUnknown;
        verdict.observe_state = StageState::Unknown;
        verdict.discriminate_state = StageState::Unknown;
        verdict.missing = vec![ts_tested_caller_summary(
            &owner.name,
            tested_callers(),
            verdict.missing.first().map_or("", String::as_str),
        )];
    }
    // RIPR-SPEC-0246 rule 7: a setup hook that calls the owner outside every
    // test body. It reads an actionable gap, never a credit.
    let hook_owner_unknown = !ladder_exposed
        && !reach_only_through_module_entry
        && static_limit.is_none()
        && strong_oracle_present
        && !observation_confirmed
        && matches!(verdict.class, ExposureClass::WeaklyExposed)
        && matches!(probe_shape.family, ProbeFamily::SideEffect)
        && super::hook_owner_guard::setup_hook_calls_owner(
            related_candidates,
            owner,
            reexport_index,
            alias_map,
            workspace_root,
        );
    if hook_owner_unknown {
        verdict.class = ExposureClass::StaticUnknown;
        verdict.observe_state = StageState::Unknown;
        verdict.discriminate_state = StageState::Unknown;
        verdict.missing = vec![format!(
            "A synchronous mocha setup hook calls `{}` outside every test body, and no related test asserts the changed effect through a call it makes; whether a test observes what the hook set is not established either way.",
            owner.name
        )];
    }
    // After every rule that names a shape of its own.
    let mut inputs_hide_change = false;
    if matches!(verdict.class, ExposureClass::Exposed)
        && let Some(unseen) = unseen_by_tested_inputs()
    {
        inputs_hide_change = true;
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.observe_state = StageState::Weak;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![unseen];
    }
    match &render_reading {
        Some(TsRenderReading::Unseen(missing))
            // A gap already found in a plain function names the value to
            // check, which is the better advice.
            if matches!(verdict.class, ExposureClass::Exposed)
                || (matches!(verdict.class, ExposureClass::WeaklyExposed)
                    && has_oracle_eligible_relation
                    && owner.owner_kind == OwnerKind::Component) =>
        {
            if callers_are_tested() {
                // A test of a caller may notice what these tests do not.
                tested_caller_unknown = true;
                verdict.class = ExposureClass::StaticUnknown;
                verdict.observe_state = StageState::Unknown;
                verdict.discriminate_state = StageState::Unknown;
                verdict.missing = vec![ts_tested_caller_summary(
                    &owner.name,
                    tested_callers(),
                    missing,
                )];
            } else {
                verdict.class = ExposureClass::WeaklyExposed;
                verdict.discriminate_state = StageState::Weak;
                verdict.missing = vec![missing.clone()];
                verdict.next_step = Some(ts_render_unseen_next_step(owner));
                verdict.input_not_shown = true;
            }
        }
        Some(TsRenderReading::Seen(test, assertion))
            if static_limit.is_none()
                && !literal_already_expected
                && !hook_owner_unknown
                && matches!(
                    verdict.class,
                    ExposureClass::WeaklyExposed | ExposureClass::StaticUnknown
                ) =>
        {
            tested_caller_unknown = false;
            verdict.class = ExposureClass::Exposed;
            verdict.observe_state = StageState::Yes;
            verdict.discriminate_state = StageState::Yes;
            verdict.missing = vec![ts_render_seen_summary(owner, test, assertion)];
        }
        _ => {}
    }
    // The step back for a tested caller, for the rules that read the owner's
    // own assertions.
    let own_tests_blind =
        inputs_hide_change || !loose_demoted.is_empty() || error_facts.reads_moved_error_keys();
    if own_tests_blind
        && !is_constant
        && static_limit.is_none()
        && matches!(verdict.class, ExposureClass::WeaklyExposed)
        && callers_may_notice()
    {
        tested_caller_unknown = true;
        ts_leave_to_tested_callers(&mut verdict, &owner.name, tested_callers());
    }
    // #9874: credit only an exact retry/count witness. All other counted
    // loop shapes continue through the rule 8 abstention below.
    let loop_count_credit = if context.single_line_replacement
        && static_limit.is_none()
        && matches!(verdict.class, ExposureClass::WeaklyExposed)
        && strongest_strength >= OracleStrength::Strong.rank()
    {
        super::loop_count_credit::discriminates(
            old_line_text,
            line_text,
            line,
            owner,
            related_candidates,
            workspace_root,
        )
    } else {
        None
    };
    if let Some(witness) = &loop_count_credit {
        verdict.class = ExposureClass::Exposed;
        verdict.observe_state = StageState::Yes;
        verdict.discriminate_state = StageState::Yes;
        verdict.missing = vec![format!(
            "The related test `{}` ({}:{}) passes {} attempts and asserts {} calls; the modeled rejecting path gives {} calls after the change.",
            witness.test_name,
            normalized_path(&witness.test_file),
            witness.assertion_line,
            witness.input,
            witness.before,
            witness.after
        )];
    }
    // #19024: a changed `??` default that a related test applies (the option
    // omitted) and whose whole result an exact literal oracle pins.
    if static_limit.is_none()
        && matches!(verdict.class, ExposureClass::WeaklyExposed)
        && strongest_strength >= OracleStrength::Strong.rank()
        && let Some(change) =
            old_line_text.and_then(|old| NullishChainChange::read(old, line_text, &owner.params))
        && let Some(witness) = ts_omitted_default_witness(
            &change,
            line_text,
            owner,
            related_candidates,
            alias_map,
            workspace_root,
        )
    {
        // #20429: the default applies, and the result can still be the same
        // for both defaults (`slugify("abc")` for a `lower` flag).
        if let Some(unseen) = unseen_by_tested_inputs() {
            verdict.missing = vec![unseen];
            if callers_may_notice() {
                tested_caller_unknown = true;
                ts_leave_to_tested_callers(&mut verdict, &owner.name, tested_callers());
            }
        } else {
            verdict.class = ExposureClass::Exposed;
            verdict.observe_state = StageState::Yes;
            verdict.discriminate_state = StageState::Yes;
            verdict.missing = vec![witness];
        }
    }
    // RIPR-SPEC-0246 rule 8: a counted-loop header change that a related test
    // reads only through a mock call count. The ladder's predicate-boundary
    // gap does not apply to a loop header, so the iteration count is unknown.
    let loop_count_unknown = matches!(verdict.class, ExposureClass::WeaklyExposed)
        && strongest_strength >= OracleStrength::Strong.rank()
        && super::loop_count_guard::ts_loop_count_unmodeled(
            old_line_text,
            line_text,
            owner,
            related_candidates,
            alias_map,
            workspace_root,
        );
    if loop_count_unknown {
        verdict.class = ExposureClass::StaticUnknown;
        verdict.observe_state = StageState::Unknown;
        verdict.discriminate_state = StageState::Unknown;
        verdict.missing = vec![format!(
            "The change to `{}` rewrites a counted loop header, and the related tests observe it only through a mock call count; the adapter does not model how many iterations the loop runs, so whether the count discriminates the change is not established.",
            owner.name
        )];
    }
    // #10704: infection the adapter can state. An unmodeled change shape
    // fails closed to `infection_unknown`; a changed line under an `if` arm
    // no related test call enters reads `reachable_unrevealed` with infection
    // `no`, never `weakly_exposed` with an "assertion too weak" row.
    let mut infection: Option<TsInfectionVerdict> = None;
    let mut removed_default_unused = false;
    if static_limit.is_none() {
        let weak = matches!(verdict.class, ExposureClass::WeaklyExposed);
        let exposed = matches!(verdict.class, ExposureClass::Exposed);
        let is_predicate = matches!(probe_shape.family, ProbeFamily::Predicate);
        let unmodeled_shape = if standalone_default {
            Some(super::infection_shape::unmodeled_default_parameter())
        } else {
            super::infection_shape::ts_unmodeled_infection(old_line_text, line_text, is_predicate)
        };
        // The stronger fact wins: a changed line no test input enters is
        // infection `no`, whatever shape the edit has.
        let untaken = if weak && !is_predicate {
            ts_unentered_guard(&post_ladder_context)
                .or_else(|| ts_unentered_returned_method(&post_ladder_context))
                .or_else(|| ts_unrendered_jsx_arm(&post_ladder_context))
        } else {
            None
        };
        let unused_default = if weak && untaken.is_none() {
            ts_unused_default(&post_ladder_context)
        } else {
            None
        };
        // #18937: a ternary condition an earlier early-exit guard already
        // decides, so its dead arm can never differ under any input that
        // reaches the line.
        let guard_decided = if context.single_line_replacement {
            old_line_text.and_then(|old| {
                owner.source_text.as_deref().and_then(|source| {
                    super::guard_decided_guard::guard_decided_condition(
                        source,
                        owner.source_start_line(),
                        line,
                        old,
                        line_text,
                    )
                })
            })
        } else {
            None
        };
        // A changed message can share a line with the condition. The
        // condition runs even when the guarded throw is never entered.
        if is_predicate
            && (weak || exposed)
            && let Some(guard) = ts_unentered_inline_throw(&post_ladder_context)
        {
            verdict.class = ExposureClass::ReachableUnrevealed;
            verdict.discriminate_state = StageState::Unknown;
            verdict.missing = vec![format!(
                "No related test call enters `{}` in `{}`: {}. The changed throw never runs. Add a test input that enters the guard.",
                guard.condition, owner.name, guard.observed
            )];
            infection = Some(TsInfectionVerdict {
                state: StageState::No,
                shape: "branch_not_entered",
                summary: format!(
                    "No related test call enters `{}`: {}.",
                    guard.condition, guard.observed
                ),
            });
        } else if let Some(guard) = untaken {
            verdict.class = ExposureClass::ReachableUnrevealed;
            verdict.discriminate_state = StageState::Unknown;
            verdict.missing = vec![guard.missing(&owner.name)];
            infection = Some(TsInfectionVerdict {
                state: StageState::No,
                shape: "branch_not_entered",
                summary: if guard.past_early_exit {
                    format!(
                        "No related test call gets past the early exit to the changed line, which needs `{}`: {}.",
                        guard.condition, guard.observed
                    )
                } else {
                    format!(
                        "No related test call enters `{}`: {}.",
                        guard.condition, guard.observed
                    )
                },
            });
        } else if let Some(guard) = guard
            && (weak || exposed)
            && guard_observer.is_none()
            && (predicate_guard.is_none() || guard.example.is_none())
        {
            // #21930: the return in the new arm can have a separate finding.
            // Entering it alone establishes no difference in observed output.
            let (shape, reason) = if guard.reflowed {
                (
                    "changed_return_guard",
                    format!(
                        "No exact assertion on `{}` is shown to distinguish the results of the two guards.",
                        owner.name
                    ),
                )
            } else {
                (
                    "added_return_guard",
                    format!(
                        "An input on which an exact assertion distinguishes the new guarded return in `{}` from the previous result is unconfirmed.",
                        owner.name
                    ),
                )
            };
            verdict.class = ExposureClass::InfectionUnknown;
            verdict.observe_state = StageState::Unknown;
            verdict.discriminate_state = StageState::Unknown;
            verdict.missing = vec![reason.clone()];
            infection = Some(TsInfectionVerdict {
                state: StageState::Unknown,
                shape,
                summary: reason,
            });
        } else if let Some(unused) = unused_default {
            removed_default_unused =
                unused.edit == super::unused_default_guard::DefaultEdit::Removed;
            verdict.class = ExposureClass::ReachableUnrevealed;
            verdict.discriminate_state = StageState::Unknown;
            verdict.missing = vec![ts_unused_default_missing(&owner.name, &unused)];
            infection = Some(TsInfectionVerdict {
                state: StageState::No,
                shape: "default_not_applied",
                summary: format!(
                    "No related call lets the {}default of `{}` apply: {}.",
                    if removed_default_unused {
                        "removed "
                    } else {
                        ""
                    },
                    unused.parameter,
                    unused.observed
                ),
            });
        } else if exposed
            && context.single_line_replacement
            && matches!(probe_shape.family, ProbeFamily::SideEffect)
            && owner.method_kind == TypeScriptMethodKind::Getter
            && let Some(field) = old_line_text.and_then(|old| {
                super::getter_query_guard::unwitnessed_string_branch(
                    owner,
                    owners,
                    (old, line_text),
                    related_candidates,
                    sources?,
                    alias_map,
                    workspace_root,
                )
            })
        {
            verdict.class = ExposureClass::InfectionUnknown;
            verdict.observe_state = StageState::Unknown;
            verdict.discriminate_state = StageState::Unknown;
            let reason = format!(
                "A related test constructs the receiver and checks its query string. The observed strings in `{field}` account for that output, but the constructor's runtime field values at the changed type check are unresolved."
            );
            verdict.missing = vec![reason.clone()];
            infection = Some(TsInfectionVerdict {
                state: StageState::Unknown,
                shape: "query_getter_field_type",
                summary: reason,
            });
        } else if let Some(decided) = &guard_decided
            && (weak || exposed)
        {
            verdict.class = ExposureClass::InfectionUnknown;
            verdict.observe_state = StageState::Unknown;
            verdict.discriminate_state = StageState::Unknown;
            verdict.missing = vec![format!(
                "The change to `{}` edits a condition an earlier guard already decides: `{}` is always {} past the guard `if ({})`, so the arm it selects can never run and no test input that reaches this line can tell the edit apart. No assertion is requested until a test input is shown to change the behavior.",
                owner.name, decided.condition, decided.decided, decided.guard
            )];
            infection = Some(TsInfectionVerdict {
                state: StageState::Unknown,
                shape: "guard_decided_condition",
                summary: format!(
                    "The earlier guard `if ({})` already decides `{}` (always {} past it), so the edited condition or its dead arm is not established to change behavior for any input that reaches this line.",
                    decided.guard, decided.condition, decided.decided
                ),
            });
        } else if let Some(shape) = &unmodeled_shape
            && shape.shape == "default_parameter"
            && weak
            && ts_default_applied(&post_ladder_context)
        {
            // #14817: every related call this rule reads omits the changed
            // default, so the new default runs on those calls: infection is
            // `yes`. A filling call the body-only reader cannot see would
            // not undo that. Unless #17065 value-aware witness credits the
            // assertion, the class stays as the ladder read it.
            infection = Some(TsInfectionVerdict {
                state: StageState::Yes,
                shape: "default_applied",
                summary: "Every related test call ripr read omits the changed default parameter, so the new default applies on those calls.".to_string(),
            });
        } else if let Some(shape) = unmodeled_shape
            && (weak || (exposed && shape.behavior_neutral))
            && !line_unreached
            // The join rule already checked whether these same test inputs take
            // the fallback and distinguish its separator in the resulting string.
            && !(shape.shape == "fallback_literal" && unwitnessed_input_class.as_ref()
                .is_some_and(|change| matches!(change.kind, TsInputClassKind::JoinSeparator(_))))
            && !(shape.shape == "literal_return"
                && weak
                && context.single_line_replacement
                && ts_selected_switch_return(&post_ladder_context))
            // What the tested inputs show is known: both versions were run.
            && (shape.behavior_neutral || !inputs_hide_change)
        {
            verdict.class = ExposureClass::InfectionUnknown;
            verdict.observe_state = StageState::Unknown;
            verdict.discriminate_state = StageState::Unknown;
            let reason = if returned_expression_unexercised && shape.shape == "arithmetic_noop" {
                "the old and new return expressions give the same number for every literal call observed by a strong assertion"
            } else {
                shape.reason
            };
            verdict.missing = vec![format!(
                "The change to `{}` is a `{}` edit: {reason}. No assertion is requested until a test input is shown to change the behavior.",
                owner.name, shape.shape
            )];
            // #15306: the unpinned arm stays named under the unknown reading.
            if let Some((change, expected)) = &literal_arm_unpinned {
                verdict
                    .missing
                    .push(ts_literal_arm_unpinned_line(&owner.name, change, expected));
            }
            infection = Some(TsInfectionVerdict {
                state: StageState::Unknown,
                shape: shape.shape,
                summary: format!(
                    "TypeScript preview adapter does not model infection for this `{}` edit: {}.",
                    shape.shape, reason
                ),
            });
        }
    }
    // #21650: a `.then` fulfilment handler runs only when its promise
    // fulfils; a rejected input on every related call never enters it.
    if matches!(
        verdict.class,
        ExposureClass::Exposed | ExposureClass::WeaklyExposed
    ) && let Some(parameter) = super::then_handler_rejected::parameter_rejected_on_every_call(
        line,
        line_text,
        old_line_text.filter(|_| context.single_line_replacement),
        owner,
        related_candidates,
        all_tests,
        super::then_handler_rejected::WorkspaceReach {
            sources: sources.filter(|_| context.collection_member_scan.workspace_read_complete),
            reexport_index,
            alias_map,
            workspace_root,
        },
    ) {
        verdict.class = ExposureClass::ReachableUnrevealed;
        verdict.discriminate_state = StageState::Unknown;
        verdict.missing = vec![format!(
            "The change to `{}` sits inside a `.then` fulfilment handler: the related test calls that were read each pass `{parameter}` a `Promise.reject(..)`, so those calls do not run the handler holding this line. Add a case whose `{parameter}` fulfils, and assert on what the handler produces.",
            owner.name
        )];
        infection = Some(TsInfectionVerdict {
            state: StageState::No,
            shape: "branch_not_entered",
            summary: format!(
                "No related test call that was read runs the `.then` handler: each passes `{parameter}` a rejected promise."
            ),
        });
    }
    // #17065: after `default_applied` infection, promote to `exposed` when
    // value-aware evaluation shows the exact assertion tracks the old vs new
    // default on every omitting call read here.
    if static_limit.is_none()
        && matches!(verdict.class, ExposureClass::WeaklyExposed)
        && strongest_strength >= OracleStrength::Strong.rank()
        && infection
            .as_ref()
            .is_some_and(|infection| infection.shape == "default_applied")
        && let (Some(old), Some(source)) = (old_line_text, owner.source_text.as_deref())
        && let Some(changed) = line.checked_sub(owner.start_line)
        && let Some(binding) = super::unused_default_guard::changed_default_binding(
            &owner.file,
            source,
            changed,
            line_text,
            old,
        )
        && ts_default_applied(&post_ladder_context)
        && let Some(witness) = super::default_parameter_witness::ts_changed_default_value_witness(
            owner,
            related_candidates,
            alias_map,
            workspace_root,
            &binding,
        )
    {
        verdict.class = ExposureClass::Exposed;
        verdict.observe_state = StageState::Yes;
        verdict.discriminate_state = StageState::Yes;
        verdict.missing = vec![witness];
    }
    // A statement inside a hook callback can look like an immediate
    // effect of the owner. Rendering alone does not tie the assertion to
    // that effect (#21733). Do not suggest a repair target.
    let unverified_callback =
        static_limit.is_none() && hook_edit.as_ref().is_some_and(|edit| edit.block_callback);
    if unverified_callback && verdict.class == ExposureClass::Exposed {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.observe_state = StageState::Weak;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![
            "A related test reaches the owner, but ripr could not tie its assertion to the changed statement inside the React hook callback.".to_string()
        ];
    }
    // #19164: the input can reach the changed fallback, but direct equality
    // on the call alone does not establish discrimination of that value.
    // Rule 9c may already have withdrawn that equality; the tests as written
    // still show that the input reaches the fallback.
    if static_limit.is_none()
        && context.single_line_replacement
        && (verdict.class == ExposureClass::Exposed
            || (!pending_demoted.is_empty()
                && infection
                    .as_ref()
                    .is_some_and(|infection| infection.shape == "fallback_literal")))
        && matches!(probe_shape.family, ProbeFamily::ReturnValue)
        && let Some(change) =
            old_line_text.and_then(|old| super::returned_option_guard::read(owner, old, line_text))
        && only_direct_omitted_option_calls(
            owner,
            written_candidates,
            alias_map,
            workspace_root,
            &change,
        )
    {
        infection = None;
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.observe_state = StageState::Yes;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![format!(
            "The related tests omit the option in `{}`, but {}. Check the value produced by the changed fallback.",
            owner.name, change.reason
        )];
    }
    // #21212: a function with several changed lines, whose whole result a test
    // compares. The ladder could not tie this one line to that assertion, which
    // is no evidence of a gap.
    let rewritten_owner_check = if static_limit.is_none()
        && infection.is_none()
        && context.several_owner_lines_changed
        && matches!(verdict.class, ExposureClass::WeaklyExposed)
        && plain_boundary_limitation.is_some()
        && verdict.missing.first() == plain_boundary_limitation.as_ref()
    {
        super::rewritten_owner::whole_result_check(
            owner,
            (line, line_text),
            &predicate_boundary,
            related_candidates,
            alias_map,
            workspace_root,
        )
    } else {
        None
    };
    if let Some(check) = &rewritten_owner_check {
        verdict.class = ExposureClass::InfectionUnknown;
        verdict.observe_state = StageState::Unknown;
        verdict.discriminate_state = StageState::Unknown;
        let reason = format!(
            "Several lines of `{}` changed, and ripr cannot tell what this one does to its result. The test `{}` ({}:{}) compares the whole result with an exact value, so it may already notice a mistake here.",
            owner.name,
            check.test_name,
            normalized_path(&check.test_file),
            check.line
        );
        verdict.missing = vec![reason.clone()];
        infection = Some(TsInfectionVerdict {
            state: StageState::Unknown,
            shape: super::rewritten_owner::SHAPE,
            summary: reason,
        });
    }
    let TsLadderVerdict {
        class,
        observe_state,
        discriminate_state,
        mut missing,
        next_step: post_ladder_next_step,
        input_not_shown,
    } = verdict;
    // #17571: a weak reading whose related test holds an assertion the adapter
    // does not read (an unknown matcher, a page query, a callback the page
    // calls). The test may notice the change, so no gap is claimed. A changed
    // comparison whose boundary input no related call passes is a gap whatever
    // the matcher reads.
    let every_call_misses_the_boundary = matches!(&boundary_fact, Some(Some(_)))
        && related_candidates.iter().all(|candidate| {
            // The missed-boundary reading wants a recognized matcher. Which
            // input the calls pass does not depend on the matcher.
            let mut test = candidate.test.clone();
            test.assertion_admission = TypeScriptAssertionAdmission::Recognized;
            let mut candidate = *candidate;
            candidate.test = &test;
            let fact = boundary_fact.as_ref().and_then(Option::as_ref);
            row_activation(&candidate, fact) == TypeScriptPredicateActivation::MissedBoundary
                // A function `big` that returns "big" does not call itself.
                || row_boundary_input_activation(
                    fact,
                    owner,
                    &candidate,
                    all_tests,
                    &unshadowed_owner_namespace_receivers(
                        &test,
                        owner,
                        alias_map,
                        workspace_root,
                    ),
                    alias_map,
                    workspace_root,
                    owner_module_names_owner_once_outside_text,
                ) == TypeScriptPredicateActivation::MissedBoundary
        });
    let unread_check = (matches!(class, ExposureClass::WeaklyExposed)
        && matches!(
            strongest_kind,
            OracleKind::Unknown | OracleKind::SmokeOnly | OracleKind::RelationalCheck
        )
        && render_reading.is_none()
        && !push_raw_eligible
        && closure_count.is_none()
        && !every_call_misses_the_boundary)
        .then(|| {
            // A literal text query is compared with the text the line renders.
            let rendered_text: Vec<&str> = if probe_shape.family == ProbeFamily::ReturnValue
                && owner.owner_kind == OwnerKind::Component
            {
                std::iter::once(line_text).chain(old_line_text).collect()
            } else {
                Vec::new()
            };
            unread_check::first_unread_check(
                owner,
                &strongest_kind,
                related_candidates,
                &rendered_text,
                alias_map,
                workspace_root,
            )
        })
        .flatten();
    let (class, observe_state, discriminate_state) = match &unread_check {
        Some(check) => {
            missing = vec![check.missing(&owner.name)];
            (
                ExposureClass::StaticUnknown,
                StageState::Unknown,
                StageState::Unknown,
            )
        }
        None => (class, observe_state, discriminate_state),
    };
    let infection_unknown_class = matches!(class, ExposureClass::InfectionUnknown);
    let static_unknown_by_mock = matches!(class, ExposureClass::StaticUnknown)
        && !prototype_written_unknown
        && !alias_gap_unknown
        && !ladder_unresolved_unknown
        && !ladder_entry_unknown
        && !tested_caller_unknown
        && !hook_owner_unknown
        && !loop_count_unknown
        && unread_check.is_none();
    // #10440: a `#private` owner's unknown is unmodeled reach through a public
    // caller, not an assertion in an unresolved callback.
    let named_member_reach_unknown =
        matches!(class, ExposureClass::StaticUnknown) && named_object_site.is_some();
    // #18359: so is reach through modules a test loads by a computed path.
    // #20700: and reach through a component file ripr does not read.
    // #18376: and reach through more cross-module importers than ripr follows.
    // #16962: an unrecognised runner's reach is likewise unresolved.
    let private_reach_unknown = matches!(class, ExposureClass::StaticUnknown)
        && (private_member_unknown
            || untraced_reach.is_some()
            || caller_reach_unknown
            || fan_in_limited_unknown
            || unrecognized_runner_unknown);
    let unresolved_callback_unknown = matches!(class, ExposureClass::StaticUnknown)
        && !private_member_unknown
        && untraced_reach.is_none()
        && !caller_reach_unknown
        && !fan_in_limited_unknown
        && !unrecognized_runner_unknown
        && (ladder_unresolved_unknown || hook_owner_unknown);
    let entry_reach_unknown = matches!(class, ExposureClass::StaticUnknown)
        && (ladder_entry_unknown || tested_caller_unknown);
    // Collect named TS-specific limitations (RIPR-SPEC-0085 §PR4 taxonomy).
    // These are ADDITIVE evidence lines; existing `static_limit_kind` is
    // unchanged. Outside rule 8 a static limit is advisory: an `exposed`
    // finding does not carry `typescript_mock_only_observer`, whose text says
    // the observed behavior is opaque (RIPR-SPEC-0243).
    let named_limitations_from_static: Vec<TypeScriptNamedLimitation> = static_limit
        .as_ref()
        .and_then(|limit| {
            named_limitation_for_static_limit(
                limit,
                file,
                line,
                &context.mock_paths,
                related_candidates,
            )
        })
        .filter(|limitation| {
            !(matches!(class, ExposureClass::Exposed)
                && limitation.name == "typescript_mock_only_observer")
        })
        .into_iter()
        .collect();
    if let Some(limit) = &static_limit {
        missing.push(limit.missing.clone());
    }
    if !matches!(class, ExposureClass::Exposed) {
        missing.extend(ts_loose_literal_demotion_missing(&loose_demoted));
        missing.extend(binding_demoted.missing(&owner.name));
        missing.extend(pending_missing);
    }

    // #17779: a strictness flip whose guarded branch returns a compared
    // operand names no boundary input a test is known to tell apart.
    let boundary_arm_operand = (matches!(class, ExposureClass::WeaklyExposed)
        && context.single_line_replacement)
        .then_some(old_line_text)
        .flatten()
        .and_then(|old| ts_boundary_arm_returns_compared_operand(old, line_text))
        .zip(match &predicate_boundary {
            TsPredicateBoundary::Parsed {
                left,
                right,
                nullish: false,
            } => Some((left.clone(), right.clone())),
            _ => None,
        });
    if let Some((returned, (left, right))) = &boundary_arm_operand {
        missing.push(ts_boundary_arm_returns_operand_missing(
            returned, left, right,
        ));
    }
    // #17417: when the missing evidence is an activating input, the generic
    // changed-value discriminator would ask for another exact assertion on
    // an input that cannot tell the versions apart, so no target shape is
    // named and the repair packet stays withheld.
    let missing_discriminators = if matches!(class, ExposureClass::WeaklyExposed)
        && assertion_gap.is_none()
        && !unverified_callback
        && !recursive_boundary_unresolved
        && has_owner_call_evidence
        && static_limit.is_none()
        && boundary_arm_operand.is_none()
        && !input_not_shown
        && (field_gap.is_none()
            || predicate_activations.iter().all(|a| *a == TypeScriptPredicateActivation::MissedBoundary))
        // #18936: the changed line's own discriminator (`return value ==
        // true`) is what every assertion already checks; requesting it again
        // would be a repair that passes on both versions.
        && !literal_already_expected
    {
        let mut facts = typescript_missing_discriminators(
            &boundary_shape,
            line,
            boundary_text,
            flow_sink.as_ref(),
        );
        if let Some(guard) = predicate_guard
            && guard.example.is_some()
        {
            facts = vec![MissingDiscriminatorFact::equality_spelled(
                guard.label().to_owned(),
                if guard.reflowed {
                    format!(
                        "The two conditions at line {line} give different return values for this input."
                    )
                } else {
                    format!(
                        "This input enters the guard at line {line} and separates the guarded and previous returns."
                    )
                },
                flow_sink.clone(),
            )];
        }
        if let Some(expected) = closure_count {
            facts = vec![MissingDiscriminatorFact::equality_spelled(
                format!("callback count after two calls to the same wrapper == {expected}"),
                "The changed closure controls whether the callback runs again.".to_string(),
                flow_sink.clone(),
            )];
        }
        // #17566: on a one-line object literal the line-text reader names the
        // first field (`tag == 'div'`); when the old and new lines tell which
        // single field changed, name that field instead.
        if let (ProbeFamily::FieldConstruction, Some(field), false) = (
            &boundary_shape.family,
            changed_field.as_ref(),
            facts.is_empty(),
        ) {
            facts = vec![MissingDiscriminatorFact::equality_spelled(
                format!("{} == {}", field.key, field.value),
                typescript_missing_discriminator_reason(&probe_shape.family, line),
                flow_sink.clone(),
            )];
        }
        if facts.is_empty() {
            let change = old_line_text
                .and_then(|old| NullishChainChange::read(old, line_text, &owner.params));
            facts.extend(change.and_then(|change| {
                ts_unexercised_default_discriminator(
                    owner,
                    &change,
                    line,
                    related_candidates,
                    alias_map,
                    workspace_root,
                    flow_sink.as_ref(),
                )
            }));
        }
        facts
    } else {
        Vec::new()
    };

    let id_path: String = file
        .display()
        .to_string()
        .chars()
        .map(|c| if c == '/' || c == '\\' { '_' } else { c })
        .collect();
    // #14381: an unrecognised plain value declaration presents as a value;
    // every analysis decision above and below reads `probe_shape`.
    // As with a plain declaration, present the known shape without changing
    // which assertions the classifier credits (#21733).
    let (family, delta) =
        if !probe_shape.specific && hook_edit.as_ref().is_some_and(|edit| edit.call_effect) {
            (ProbeFamily::SideEffect, DeltaKind::Effect)
        } else {
            presented_typescript_shape(&probe_shape, line_text)
        };
    let expected_sinks = if probe_shape.specific {
        probes::expected_sinks(line_text, &family)
    } else {
        Vec::new()
    };
    let required_oracles = if probe_shape.specific {
        probes::required_oracles(line_text, &family)
    } else {
        Vec::new()
    };
    let owner_sym = owner.symbol_id();
    let ts_probe_id = fingerprint_probe_id(
        "probe",
        &id_path,
        "typescript_preview",
        owner_sym.0.as_str(),
        &normalize_expression(line_text),
        1,
    );
    let probe = Probe {
        before_condition: None,
        id: ts_probe_id,
        location: SourceLocation::new(file.to_string_lossy().as_ref(), line, 1),
        owner: Some(owner_sym),
        family: family.clone(),
        delta,
        before: None,
        after: Some(line_text.to_string()),
        expression: line_text.to_string(),
        expected_sinks,
        required_oracles,
    };
    let mut actionability = match &context.unrecognized_runner {
        Some(runner) if unrecognized_runner_unknown => {
            TypeScriptActionability::for_unrecognized_runner(runner)
        }
        _ => typescript_actionability_for(
            &class,
            static_limit.as_ref(),
            has_owner_call_evidence,
            &missing_discriminators,
            observed_evidence_label(&related),
            private_member_unknown,
        ),
    };
    if callback_runner_unknown && class == ExposureClass::StaticUnknown && static_limit.is_none() {
        actionability.why_not_actionable =
            "the existing callback assertion might not run under the package's test command"
                .to_string();
        actionability.repair_route =
            "Check that Node loads both files as CommonJS, the test command selects the existing callback test, and setup code leaves its assertion intact.".to_string();
        actionability.evidence_needed = "a test command that runs the existing callback assertion";
    }
    missing.push(actionability.missing_summary());

    // #5495: the row-local miss is assigned last, from the final class, and
    // writes only `RelatedTest::miss`; nothing above or below reads it.
    assign_row_misses(
        &TsRowMissContext {
            class: &class,
            static_limited: static_limit.is_some(),
            probe_shape: &probe_shape,
            line_text,
            owner,
            alias_map,
            workspace_root,
            credits: CreditFacts {
                mock_facts: &mock_facts,
                pin_facts: &pin_facts,
                push_facts: &push_facts,
                returned_array_pins: &returned_array_pins,
                old_line_text,
                changed_field: changed_field.as_ref(),
                changed_fields: changed_fields.as_deref().unwrap_or(&[]),
                unchanged_shorthand,
                changed_return: changed_return.as_ref(),
                key_change: key_change.as_ref(),
                constant_key: constant_key.as_ref(),
            },
            discriminator: missing_discriminators.first(),
            error_facts: &error_facts,
        },
        &row_evidence,
        &mut related,
    );

    // #6594. Rule 4 grades the payload for this edit. The row retains the
    // extracted assertion (#5525). A changed cause can also set message_only
    // even when both messages read the same, so require a distinct pair.
    let message_payload_unconfirmed = error_facts.message_only
        && matches!(
            (&error_facts.old_message, &error_facts.new_message),
            (Some(old), Some(new)) if old != new
        )
        && probe_shape.family == ProbeFamily::ErrorPath
        && strongest_kind == OracleKind::BroadError
        && !missing_discriminators.is_empty()
        && related.iter().any(|row| {
            row.oracle_kind == OracleKind::ExactErrorVariant
                && row.oracle_strength == OracleStrength::Strong
        });
    // A payload that does tell the messages apart got no credit because its
    // callback could not be tied to a call of the owner (#18869). The gap is
    // that call, not the asserted message.
    let separating_payload_untied = message_payload_unconfirmed
        && related_candidates.iter().any(|candidate| {
            candidate_observes_owner_call(candidate)
                && candidate.test.assertions.iter().any(|assertion| {
                    matches!(assertion.oracle_kind, OracleKind::ExactErrorVariant)
                        && assertion.error_payload.as_ref().is_some_and(|payload| {
                            error_payload_credits(payload, &error_facts)
                                && !matched_object_misses_edit(payload, &error_facts)
                        })
                })
        });
    if named_object_site.is_some() {
        for site in &context.named_object_sites {
            // A dynamic title can be a real registration without an indexed
            // test. Link the source evidence without inventing a runtime title.
            if let Some(name) = &site.title
                && !related
                    .iter()
                    .any(|t| t.file == site.file && t.line == site.registration && t.name == *name)
            {
                related.push(RelatedTest {
                    name: name.clone(),
                    file: site.file.clone(),
                    line: site.registration,
                    oracle: None,
                    oracle_kind: OracleKind::Unknown,
                    oracle_strength: OracleStrength::Unknown,
                    relation_reason: Some(crate::domain::RelationReason::ImportPathAffinity),
                    relation_confidence: Some(crate::domain::RelationConfidence::Low),
                    miss: None,
                    role: crate::domain::RelatedTestRole::ExaminedOnly,
                    miss_support: None,
                });
            }
        }
    }
    let related_count = related.len();
    let reach_summary = if named_object_site.is_some() {
        format!(
            "{} named-object reference(s) in test registrations point to `{}`. The analyzer linked {} indexed test title(s).",
            context.named_object_sites.len(),
            owner.name,
            related_count
        )
    } else {
        format!(
            "{} related test(s) found for owner `{}`",
            related_count, owner.name
        )
    };
    let reach = StageEvidence::new(reach_state.clone(), Confidence::Low, &reach_summary);
    // #11034. Model the two stages together only for an already exposed
    // row. The existing negative and unknown verdicts keep precedence.
    let comparison = if matches!(class, ExposureClass::Exposed)
        && context.single_line_replacement
        && static_limit.is_none()
        && infection.is_none()
        && probe_shape.specific
        && matches!(family, ProbeFamily::Predicate)
    {
        super::direct_comparison::witness(
            owner,
            line,
            line_text,
            old_line_text,
            related_candidates,
            &predicate_activations,
            super::direct_comparison::Workspace {
                root: workspace_root,
                alias_map,
            },
        )
    } else {
        None
    };
    let (infect, propagate) = if let Some(witness) = &comparison {
        (
            StageEvidence::new(
                StageState::Yes,
                Confidence::Low,
                format!(
                    "On the literal input in `{}`, the comparison returns {} before the edit and {} after it.",
                    witness.call, witness.old, witness.new
                ),
            ),
            StageEvidence::new(
                StageState::Yes,
                Confidence::Low,
                format!(
                    "The assertion at {} compares the whole return value of `{}` with {}.",
                    witness.assertion, witness.call, witness.expected
                ),
            ),
        )
    } else {
        let infect = match &infection {
            Some(verdict) => {
                StageEvidence::new(verdict.state.clone(), Confidence::Low, &verdict.summary)
            }
            None => StageEvidence::new(
                StageState::Unknown,
                Confidence::Low,
                "TypeScript preview adapter does not yet model infection.",
            ),
        };
        let propagate = StageEvidence::new(
            StageState::Unknown,
            Confidence::Low,
            "TypeScript preview adapter does not yet model propagation.",
        );
        (infect, propagate)
    };
    let observe_summary = if push_raw_eligible && strongest_strength < OracleStrength::Strong.rank()
    {
        push_facts.wording(related_candidates).observed.to_string()
    } else if message_payload_unconfirmed && error_payload_callback_mismatch {
        // #19535 names the callback as the gap. Its payload may well tell
        // the two messages apart, so do not say that it cannot.
        format!(
            "The extracted `exact_error_variant` assertion checks a callback that does not call `{}`. Effective oracle kind: `broad_error` (rank {strongest_strength}).",
            owner.name
        )
    } else if separating_payload_untied {
        format!(
            "The extracted `exact_error_variant` assertion is not tied to a call of `{}`. Effective oracle kind: `broad_error` (rank {strongest_strength}).",
            owner.name
        )
    } else if message_payload_unconfirmed {
        format!(
            "The extracted `exact_error_variant` assertion does not establish a difference between the two messages. Effective oracle kind: `broad_error` (rank {strongest_strength})."
        )
    } else {
        format!(
            "Strongest extracted oracle kind: `{}` (rank {})",
            strongest_kind.as_str(),
            strongest_strength
        )
    };
    let observe = StageEvidence::new(observe_state, Confidence::Low, &observe_summary);
    // #19531: set only by the two strong-but-untied readings below whose
    // misses track the `exposed` rate on the Stryker corpus.
    let mut untied_strong_oracle: Option<&'static str> = None;
    let error_advice_form = super::oracle::throws_advice::throws_advice_form(
        related_candidates
            .iter()
            .filter(|candidate| candidate_observes_owner_call(candidate))
            .map(|candidate| candidate.test),
    );
    let discriminate_summary = if let Some(witness) = &loop_count_credit {
        format!(
            "For `{}`, the modeled rejecting path gives {} calls before the edit and {} after it for {} attempts.",
            witness.test_name, witness.before, witness.after, witness.input
        )
    } else if let Some(TsRenderReading::Seen(test, assertion)) = &render_reading
        && matches!(class, ExposureClass::Exposed)
    {
        ts_render_seen_summary(owner, test, assertion)
    } else if let Some(verdict) = infection
        .as_ref()
        .filter(|verdict| verdict.shape != "default_applied")
    {
        format!(
            "TypeScript preview adapter: infection is `{}` for this `{}` edit, so whether an assertion discriminates the change is not asked (#10704).",
            verdict.state.as_str(),
            verdict.shape
        )
    } else if prototype_written_unknown {
        "TypeScript preview adapter: this file writes to a prototype in a form ripr does not follow to one member, so whether a related call runs the changed body is unknown; discriminate unknown (RIPR-SPEC-0243).".to_string()
    } else if static_unknown_by_mock {
        "TypeScript preview adapter: every exposing test file mocks a module the changed line calls; discriminate unknown (RIPR-SPEC-0243 rule 8).".to_string()
    } else if unread_check.is_some() {
        "TypeScript preview adapter: a related test checks the result with a matcher, page query or callback the adapter does not read; discriminate unknown (RIPR-SPEC-0085).".to_string()
    } else if loop_count_unknown {
        "TypeScript preview adapter: the changed counted-loop header is observed only through a mock call count; the iteration count is not modeled, so discriminate unknown (RIPR-SPEC-0246 rule 8).".to_string()
    } else if ladder_entry_unknown && reach_through_closure_entry {
        // #13592: the path to the owner passes a function or constant used
        // as a value (a callback, a reviver, a combinator-built rule).
        "TypeScript preview adapter: the related tests reach the changed owner only through code that passes it, or a function that leads to it, as a value (a callback or a combinator-built constant); when that value runs is not modeled, so discriminate unknown (RIPR-SPEC-0243).".to_string()
    } else if ladder_entry_unknown && reach_only_through_cross_module_entry {
        // #13592: the caller is an export of another module that imports and
        // calls the owner (RIPR-SPEC-0243).
        "TypeScript preview adapter: the related tests reach the changed owner only through an exported function of another module that imports and calls it; discriminate unknown (RIPR-SPEC-0243).".to_string()
    } else if ladder_entry_unknown && reach_through_mixed_module_entries {
        "TypeScript preview adapter: the related tests reach the changed owner only through same-module callers or exported functions of other modules that import and call it; discriminate unknown (RIPR-SPEC-0243).".to_string()
    } else if ladder_entry_unknown {
        "TypeScript preview adapter: the related tests reach the changed owner only through a same-module caller; discriminate unknown (RIPR-SPEC-0027).".to_string()
    } else if tested_caller_unknown {
        "TypeScript preview adapter: the tests that call the changed owner do not discriminate the edit, and tests of its callers may; discriminate unknown (RIPR-SPEC-0243).".to_string()
    } else if hook_owner_unknown {
        "TypeScript preview adapter: a synchronous mocha setup hook calls the changed owner outside every test body; discriminate unknown (RIPR-SPEC-0246 rule 7).".to_string()
    } else if private_member_unknown {
        "TypeScript preview adapter: the changed owner is a `#private` class member no test can call by name; discriminate unknown (RIPR-SPEC-0243).".to_string()
    } else if let Some(site) = named_object_site {
        site.description(&owner.name)
    } else if fan_in_limited_unknown {
        format!(
            "TypeScript preview adapter: more than {MAX_CROSS_MODULE_ENTRIES} exported functions of other modules import and call the changed owner, past the limit ripr follows, so reach through them was not checked; discriminate unknown (RIPR-SPEC-0243)."
        )
    } else if let Some(UntracedReach::ComputedLoad(_)) = untraced_reach {
        "TypeScript preview adapter: a test loads modules by a computed path and one of the modules it may load imports the changed owner; which modules it loads is not modeled, so reach and discriminate are unknown (RIPR-SPEC-0243).".to_string()
    } else if let Some(UntracedReach::Component(_)) = untraced_reach {
        "TypeScript preview adapter: a test loads a component file ripr does not read, and the changed owner is reached from that component, so reach and discriminate are unknown (RIPR-SPEC-0243).".to_string()
    } else if caller_reach_unknown && called_as_setup {
        "TypeScript preview adapter: a test file calls the changed owner outside any test, and ripr does not follow which of its tests rely on that; reach and discriminate are unknown (RIPR-SPEC-0243).".to_string()
    } else if caller_reach_unknown {
        "TypeScript preview adapter: tests reach the changed owner only through other functions ripr does not follow; reach and discriminate are unknown (RIPR-SPEC-0243).".to_string()
    } else if unrecognized_runner_unknown {
        "TypeScript preview adapter: this package declares a test runner ripr does not recognise, so no related test was linked and reach is not established either way; discriminate unknown (RIPR-SPEC-0243).".to_string()
    } else if callback_runner_unknown {
        "The callback assertion targets the changed boundary. Whether the test command runs it is unknown.".to_string()
    } else if conditional_registration_unknown {
        "TypeScript preview adapter: every related test is registered under a condition or loop static analysis cannot evaluate; discriminate unknown (RIPR-SPEC-0243).".to_string()
    } else if unresolved_default_object {
        "The test calls the exported property, but its runtime binding is unresolved.".to_string()
    } else if ladder_unresolved_unknown {
        "TypeScript preview adapter: the related tests hold assertion-like code in a callback the extractor cannot resolve; discriminate unknown (RIPR-SPEC-0246 rule 4).".to_string()
    } else if ladder_exposed
        && returned_literal_expected.is_some()
        && matches!(class, ExposureClass::WeaklyExposed)
    {
        RETURNED_LITERAL_EXPECTED_SUMMARY.to_string()
    } else if ladder_exposed && !matches!(class, ExposureClass::Exposed) {
        // A post-ladder rule (RIPR-SPEC-0246, RIPR-SPEC-0248) withdrew the
        // ladder's credit; its missing line says why.
        format!(
            "TypeScript preview adapter: a change-specific rule withdrew the discrimination credit of the related `{}` oracle: {}",
            strongest_kind.as_str(),
            missing
                .first()
                .map_or("see missing evidence.", String::as_str)
        )
    } else if !boundary_witnessed && let Some(gap) = field_gap {
        gap.reason.clone()
    } else if let Some(reason) = assertion_gap {
        reason.to_string()
    } else if strongest_strength >= OracleStrength::Strong.rank() && observation_confirmed {
        format!(
            // #7752: the article follows the oracle-kind label ("an `exact_value`").
            "Related test uses {} `{}` oracle; static evidence suggests the changed behavior is discriminated.",
            crate::domain::indefinite_article(strongest_kind.as_str()),
            strongest_kind.as_str()
        )
    } else if let Some(guard) = predicate_guard
        && guard.example.is_some()
        && !boundary_witnessed
    {
        format!(
            "An exact assertion separating the guarded and previous results is unconfirmed. An example input is `{}`.",
            guard.label()
        )
    } else if strongest_strength >= OracleStrength::Strong.rank() && !boundary_witnessed {
        // RIPR-SPEC-0027: strong oracle exists but no assertion reaches the
        // changed predicate boundary. An unrecognised line shape has no
        // predicate to witness, so it must not claim one (#8672).
        match missing_discriminators.first() {
            // A computed local is the nearer reason, as in `missing` (#22023).
            _ if boundary_on_local.is_none()
                && let Some(limitation) = &spread_limitation =>
            {
                limitation.clone()
            }
            _ if !probe_shape.specific => {
                untied_strong_oracle = Some("line_shape_unrecognised");
                "TypeScript preview adapter: strong oracle found but the preview adapter does not recognise the shape of the changed line; discriminate unknown.".to_string()
            }
            Some(discriminator) => format!(
                "TypeScript preview adapter: strong oracle found but no strong assertion observes an owner call at the changed predicate boundary; missing proof: `{}`.",
                discriminator.value
            ),
            None => {
                untied_strong_oracle = Some("boundary_unwitnessed");
                "TypeScript preview adapter: strong oracle found but the changed predicate boundary is not statically witnessed by any strong assertion; discriminate unknown.".to_string()
            }
        }
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && lookup_change.is_some()
        && !lookup_witnessed
    {
        // RIPR-SPEC-0254 rule 2: the missing line names the changed keys.
        format!(
            "TypeScript preview adapter: strong oracle found but no strong assertion looks up a changed key: {}",
            missing
                .first()
                .map_or("see missing evidence.", String::as_str)
        )
    } else if let Some(reason) = &unmatched_offset {
        reason.clone()
    } else if strongest_strength >= OracleStrength::Strong.rank() && literal_arm_unpinned.is_some()
    {
        "TypeScript preview adapter: strong oracle found but every exact assertion expects another arm's result; the changed arm's old result is not pinned.".to_string()
    } else if mocked_member.is_some() {
        "TypeScript preview adapter: strong oracle found but the change is part of an argument of a mocked call whose value does not depend on it; no assertion observes that argument.".to_string()
    } else if assigned_field_unreturned.is_some() {
        "TypeScript preview adapter: strong oracle found but the changed field write lands on a parameter the owner does not return; no assertion reads that field.".to_string()
    } else if returned_literal_expected.is_some() {
        RETURNED_LITERAL_EXPECTED_SUMMARY.to_string()
    } else if returned_expression_unexercised {
        "TypeScript preview adapter: strong oracle found but its literal inputs give the old and the changed code the same value; the assertion does not discriminate the change.".to_string()
    } else if call_argument_field_unobserved {
        "TypeScript preview adapter: strong oracle found but the changed field is passed to a call outside the project; no assertion observes that argument.".to_string()
    } else if projected_read_hides_change {
        "TypeScript preview adapter: strong oracle found but what it reads of the result is the same for the old and the changed code; the assertion does not discriminate the change.".to_string()
    } else if strongest_strength >= OracleStrength::Strong.rank() {
        // RIPR-SPEC-0098: strong oracle exists but observation guard failed.
        "TypeScript preview adapter: strong oracle found but no assertion's observed_expression flows from the changed sub-expression; observation_unverified — discriminate unknown.".to_string()
    } else if push_raw_eligible && strongest_strength < OracleStrength::Strong.rank() {
        push_facts
            .wording(related_candidates)
            .discriminated
            .to_string()
    } else if let Some(discriminator) = missing_discriminators.first() {
        format!(
            "TypeScript preview adapter found no strong discriminator; missing proof: `{}`.",
            discriminator.value
        )
    } else if matches!(family, ProbeFamily::ErrorPath) {
        super::oracle::throws_advice::error_path_discriminate_summary(
            error_advice_form,
            super::oracle::throws_advice::may_handle_failure(owner, line),
        )
    } else {
        "TypeScript preview adapter found no strong discriminator; use `toBe` / `toEqual` / `toStrictEqual` to escalate. TypeScript `toThrow` forms remain broad error evidence until payload inspection lands.".to_string()
    };
    let discriminate =
        StageEvidence::new(discriminate_state, Confidence::Low, &discriminate_summary);
    let recommended = if let Some(limit) = &static_limit {
        // #17401: the limit's `repair_route` names analyzer work ("add
        // import graph support"), which a user cannot do; the next step is
        // the limit's user-facing guidance from its shared owner, which says
        // a test cannot clear a production-side limit (#17693). The route
        // stays in the `missing` evidence for analyzer triage.
        format!(
            "TypeScript preview advisory: static limit `{}`; {}; no actionable repair packet is emitted.",
            limit.kind.as_str(),
            limit
                .kind
                .next_step_for_language(Some(output_language_for(file)))
                .trim_end_matches('.')
        )
    } else if let Some(site) = named_object_site
        && class == ExposureClass::StaticUnknown
    {
        format!(
            "Inspect the named object member in {}:{} and run the project's test for that registration to check whether it observes the changed behavior.",
            normalized_path(&site.file),
            site.line
        )
    } else if let Some(step) =
        post_ladder_next_step.filter(|_| matches!(class, ExposureClass::WeaklyExposed))
    {
        step
    } else if guard_observer.is_some() && class == ExposureClass::Exposed {
        if predicate_guard.is_some_and(|guard| guard.reflowed) {
            "TypeScript preview advisory: verify the assertion distinguishes the two guard conditions.".to_string()
        } else {
            "TypeScript preview advisory: verify the assertion checks a result that differs when the new guard runs.".to_string()
        }
    } else if let Some(guard) = guard
        && !guard.predicate(line)
        && guard.example.is_some()
        && class == ExposureClass::ReachableUnrevealed
        && infection
            .as_ref()
            .is_some_and(|i| i.shape == "branch_not_entered")
    {
        // The unentered return can be the only row shown by default.
        // Share the verified input, never the predicate's repair route.
        format!(
            "Test `{}` with `{}` and check the result. This input enters the guard and distinguishes the new return from the previous one. This return has no repair packet.",
            owner.name,
            guard.label()
        )
    } else if literal_already_expected && matches!(class, ExposureClass::WeaklyExposed) {
        returned_literal_expected
            .as_ref()
            .map_or(
                crate::domain::RETURNED_LITERAL_NEXT_STEP,
                returned_literal_next_step,
            )
            .to_string()
    } else {
        match &class {
        ExposureClass::Exposed => {
            "TypeScript preview advisory: changed behavior is observed under a strong oracle; verify the assertion targets the changed boundary value.".to_string()
        }
        ExposureClass::InfectionUnknown if rewritten_owner_check.is_some() => {
            "TypeScript preview advisory: break this line on purpose and run the test named above. If it still passes, add a case that this line changes. No repair packet is emitted.".to_string()
        }
        ExposureClass::InfectionUnknown if infection.is_some() => {
            "TypeScript preview advisory: infection is not established for this edit shape, so no assertion is requested and no repair packet is emitted; show a test input that changes the behavior first.".to_string()
        }
        // #21843: the new code has no default to call for.
        ExposureClass::ReachableUnrevealed if removed_default_unused => {
            "TypeScript preview advisory: every related call passes the argument whose default was removed, so the change makes no difference to those calls; if a caller may still omit the argument, add a test call that does. No repair packet is emitted.".to_string()
        }
        ExposureClass::ReachableUnrevealed
            if infection
                .as_ref()
                .is_some_and(|infection| infection.shape == "default_not_applied") =>
        {
            "TypeScript preview advisory: every related call passes the argument whose default changed, so the default never applies; add a test call that omits it before strengthening any assertion. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown if prototype_written_unknown => {
            no_static_path_recommendation(owner)
        }
        ExposureClass::ReachableUnrevealed if infection.is_some() => {
            "TypeScript preview advisory: no related test call enters the changed branch; add a test input that enters it before strengthening any assertion. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown if tested_caller_unknown => {
            "TypeScript preview advisory: tests of a function that calls the changed owner may already notice the edit; check those tests by hand before adding one. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown if ladder_entry_unknown && reach_through_closure_entry => {
            "TypeScript preview advisory: the related test reaches the changed owner only through a callback or a value passed between functions, so that evidence cannot show whether a new assertion is needed; check that path by hand. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown
            if ladder_entry_unknown && reach_only_through_cross_module_entry =>
        {
            "TypeScript preview advisory: the related test reaches the changed owner only through an exported function of another module that imports and calls it, so that evidence cannot show whether a new assertion is needed; check that path by hand. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown
            if ladder_entry_unknown && reach_through_mixed_module_entries =>
        {
            "TypeScript preview advisory: the related tests reach the changed owner only through same-module callers or exported functions of other modules that import and call it, so that evidence cannot show whether a new assertion is needed; check that path by hand. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown if ladder_entry_unknown => {
            "TypeScript preview advisory: the related test reaches the changed owner only through a same-module caller, so that evidence cannot show whether a new assertion is needed; check that path by hand. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown if loop_count_unknown => {
            "TypeScript preview advisory: the changed counted-loop header is observed only through a mock call count the adapter cannot tie to the iteration count; that evidence cannot show whether a new assertion is needed, so check it by hand. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown if let Some(check) = &unread_check => check.next_step(),
        ExposureClass::StaticUnknown if hook_owner_unknown => {
            "TypeScript preview advisory: a mocha setup hook calls the changed owner outside every test body, so a test may observe the state it set; that evidence cannot show whether a new assertion is needed, so check it by hand. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown if private_member_unknown => {
            "TypeScript preview advisory: the changed owner is a `#private` class member, so no test can reference it directly and reach through a public method is not established; that evidence cannot show whether a new assertion is needed, so check it by hand. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown if fan_in_limited_unknown => {
            format!(
                "TypeScript preview advisory: more than {MAX_CROSS_MODULE_ENTRIES} exported functions of other modules import and call the changed owner, so reach through them was not checked; that evidence cannot show whether a new assertion is needed, so check it by hand. No repair packet is emitted."
            )
        }
        ExposureClass::StaticUnknown
            if matches!(untraced_reach, Some(UntracedReach::Component(_))) =>
        {
            "TypeScript preview advisory: tests may reach this change through a component file ripr does not read. Check by hand whether a test that renders that component asserts what this change affects, before adding a test. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown if untraced_reach.is_some() => {
            "TypeScript preview advisory: a test loads modules by a computed path (for example `import(resolve(dir, name))` over a directory listing), and a module it may load imports the changed owner; check by hand whether that test observes the change. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown if caller_reach_unknown && called_as_setup => {
            "TypeScript preview advisory: a test file calls the changed owner outside any test; check by hand whether one of its tests observes the change. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown if caller_reach_unknown => {
            "TypeScript preview advisory: a test uses a function whose code leads to the changed owner; check by hand whether that test observes the change. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown if unrecognized_runner_unknown => {
            "TypeScript preview advisory: this package declares a test runner ripr does not recognise, so no related test was linked and reach is not established; that evidence cannot show whether a new assertion is needed, so check the suite by hand. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown if callback_runner_unknown => actionability.repair_route.clone(),
        ExposureClass::StaticUnknown if conditional_registration_unknown => {
            "TypeScript preview advisory: every related test is registered under a condition or loop static analysis cannot evaluate, so whether it runs is not established; that evidence cannot show whether a new assertion is needed, so check it by hand. No repair packet is emitted.".to_string()
        }
        ExposureClass::StaticUnknown
            if alias_gap_unknown && let Some(gap) = alias_gap.as_ref() =>
        {
            gap.static_unknown_recommendation()
        }
        ExposureClass::StaticUnknown if unresolved_default_object => {
            "Check which implementation the related test calls through the default export and whether its assertion observes the changed behavior.".to_string()
        }
        ExposureClass::StaticUnknown if ladder_unresolved_unknown => {
            "TypeScript preview advisory: the related test asserts inside a callback the extractor cannot resolve (a `.then` with a rejection handler or an async `forEach`); that evidence cannot show whether a new assertion is needed, so check it by hand. No repair packet is emitted.".to_string()
        }
        ExposureClass::WeaklyExposed | ExposureClass::NoStaticPath | ExposureClass::ReachableUnrevealed
            if infection.is_none() && let Some(edit) = &hook_edit =>
        {
            edit.step.to_string()
        }
        ExposureClass::NoStaticPath if let Some(call) = &context.skipped_call => {
            skipped_call_recommendation(owner, call)
        }
        ExposureClass::NoStaticPath => untied_build_output
            .filter(|untied| untied.likely)
            .map(|untied| untied.next_step.clone())
            .unwrap_or_else(|| no_static_path_recommendation(owner)),
        // #17571: a component's returned JSX is checked through the text it
        // renders, never by equality on the element.
        _ if let Some(advice) = super::rtl_screen_query::ts_component_text_recommendation(
            owner,
            &probe_shape.family,
            line_text,
            old_line_text,
        ) =>
        {
            advice
        }
        // The Jest form of the broad-error advice offers a class reference,
        // which already failed to separate these messages. The other runners'
        // forms name the exact message, so they keep their own next step.
        // When the callback is the gap, the asserted message may already match
        // only one of them, so that case keeps its next step below.
        _ if message_payload_unconfirmed
            && !error_payload_callback_mismatch
            && !separating_payload_untied
            && error_advice_form == super::oracle::throws_advice::ThrowsAdviceForm::Jest =>
        {
            "Check the thrown or rejected message with an assertion that matches only one of the old and new messages.".to_string()
        }
        _ if push_raw_eligible && strongest_strength < OracleStrength::Strong.rank() => {
            push_facts.wording(related_candidates).next_step.to_string()
        }
        // Owner-call evidence with a named missing discriminator takes
        // precedence over the relation note: the oracle classification is
        // independent of relation credit, so the next step names the proof
        // the related test still lacks. The relation uncertainty stays
        // disclosed in `missing` and the related-test evidence lines.
        ExposureClass::WeaklyExposed if let Some(member) = &mocked_member => format!(
            "Check what the mocked `{member}` is called with, for example with `toHaveBeenCalledWith`: an exact check of the argument that `{}` passes fails on the old version.",
            owner.name
        ),
        ExposureClass::WeaklyExposed if let Some(gap) = field_gap => gap.step.clone(),
        ExposureClass::WeaklyExposed if assertion_gap.is_some() => format!(
            "Compare what `{}` returns on both versions. Check the result directly at an input where the returns differ.",
            owner.name
        ),
        ExposureClass::WeaklyExposed if recursive_boundary_unresolved || !operand_on_line => {
            "Trace the values reaching the changed comparison from the existing test before choosing another input.".to_string()
        }
        _ if let Some(discriminator) = missing_discriminators.first()
            && matches!(strongest_kind, OracleKind::BroadError)
            && error_payload_callback_mismatch =>
        {
            super::oracle::throws_advice::payload_callback_mismatch_recommendation(
                &owner.name,
                error_advice_form,
                &discriminator.value,
            )
        }
        _ if let Some(discriminator) = missing_discriminators.first()
            && matches!(strongest_kind, OracleKind::BroadError) =>
        {
            super::oracle::throws_advice::broad_error_recommendation(
                error_advice_form,
                &discriminator.value,
            )
        }
        ExposureClass::WeaklyExposed
            if strongest_strength >= OracleStrength::Strong.rank()
                && !boundary_witnessed
                && let Some(comparison) = &boundary_on_local =>
        {
            comparison.next_step(&owner.name)
        }
        // Those two readings ask for an exact value, which a changed error
        // never gives; the others already name the missing error check.
        _ if let Some(discriminator) = missing_discriminators.first()
            && matches!(family, ProbeFamily::ErrorPath)
            && matches!(strongest_kind, OracleKind::Snapshot | OracleKind::SmokeOnly) =>
        {
            format!(
                "{} The missing check is `{}`.",
                super::oracle::throws_advice::error_path_recommendation(
                    owner,
                    line,
                    error_advice_form,
                    false,
                ),
                discriminator.value
            )
        }
        _ if let Some(discriminator) = missing_discriminators.first() => {
            weak_oracle_recommendation(
                &strongest_kind,
                &discriminator.value,
                mock_payload_oracle.as_deref(),
            )
        }
        _ if !has_oracle_eligible_relation && owner.owner_kind == OwnerKind::Component => {
            "TypeScript preview advisory: related-test proximity is heuristic only; render the component in a test with an input at the changed boundary before treating this as an actionable repair target.".to_string()
        }
        _ if !has_oracle_eligible_relation => {
            "TypeScript preview advisory: related-test proximity is heuristic only; add a direct owner call before treating this as an actionable repair target.".to_string()
        }
        _ if owner.owner_kind == OwnerKind::ModuleFunction && reach_only_through_module_entry => {
            format!(
                "TypeScript preview advisory: the related test reaches `{}` only through a same-module caller with a weak oracle; add an exact-value assertion on that caller's result that depends on `{}`, and keep the finding advisory (no repair packet is emitted).",
                owner.name, owner.name
            )
        }
        _ if owner.owner_kind == OwnerKind::ModuleFunction => {
            format!(
                "TypeScript preview advisory: related module-initializer observer reaches `{}` but no safe target shape is available; add an exact value assertion for the exported value and keep the finding advisory until repair-card fields are complete.",
                owner.name
            )
        }
        // #17779: an input at the boundary may give the same result on both
        // versions, so "flip the branch" advice would send a test after it.
        _ if let Some((returned, (left, right))) = &boundary_arm_operand => {
            format!(
                "TypeScript preview advisory: the changed comparison only moves the input `{left} == {right}` into a branch that returns `{returned}`, which is the same value there; check by hand whether the code after the guard returns something else at that input before adding a boundary test. No repair packet is emitted."
            )
        }
        _ if strongest_strength >= OracleStrength::Strong.rank()
            && !input_free_field_update
            && !removed_call_change =>
        {
            if old_line_text.is_some_and(|old| ts_comparison_edit(old, line_text).is_some()) {
                crate::domain::TERNARY_COMPARISON_NEXT_STEP.to_string()
            } else {
                crate::domain::STRONG_CHECK_UNTIED_NEXT_STEP.to_string()
            }
        }
        // A local handler may turn the error into a return value (#22005).
        _ if matches!(family, ProbeFamily::ErrorPath) => {
            super::oracle::throws_advice::error_path_recommendation(
                owner,
                line,
                error_advice_form,
                matches!(strongest_kind, OracleKind::BroadError),
            )
        }
        _ => {
            "TypeScript preview advisory: add a test that exercises the changed behavior with an exact-value assertion (`toBe` / `toEqual` / `toStrictEqual`); no actionable repair packet is emitted until the target shape is explicit.".to_string()
        }
        }
    };
    let confidence_value = if matches!(class, ExposureClass::Exposed) {
        0.6
    } else {
        0.4
    };
    // #10700: the score above is a per-class constant, so name why it is
    // capped. Evidence-derived and explanatory only: it never changes the
    // score or any actionability decision.
    let mut confidence_basis = crate::domain::ConfidenceCap::for_preview(
        &class,
        &crate::domain::ConfidenceBasisInputs {
            has_related_test: has_oracle_eligible_relation,
            has_heuristic_related_test: !has_oracle_eligible_relation
                && !related_candidates.is_empty(),
            // Both guards can withhold observation from a raw exact
            // assertion. Keep that distinction in the confidence reasons.
            strong_oracle_present: strong_oracle_present
                || push_raw_eligible
                || message_payload_unconfirmed,
            // #21930 has no single required boundary. A call can even
            // supply the example and compare it to a value wrong on both sides.
            boundary_input_matched: boundary_witnessed
                || assertion_gap.is_some()
                || predicate_guard.is_some()
                || loop_count_credit.is_some(),
        },
    );

    if let Some(gap) = field_gap
        && let Some(cap) = confidence_basis
            .iter_mut()
            .find(|cap| **cap == crate::domain::ConfidenceCap::BoundaryInputNotMatched)
    {
        *cap = gap.cap;
    }

    if comparison.is_some() {
        // This calculation supplies both intermediate stages. Keep the
        // syntax-only cap, but do not contradict the two stage summaries.
        confidence_basis
            .retain(|cap| *cap != crate::domain::ConfidenceCap::PreviewStagesNotModeled);
    }

    // The selected field assertion is last for oracle metadata. Move
    // its row and activation together before selecting the headline,
    // including when several assertions check the same boundary.
    if field_order.is_some()
        && matches!(class, ExposureClass::Exposed | ExposureClass::WeaklyExposed)
        && static_limit.is_none()
    {
        related.rotate_right(1);
        predicate_activations.rotate_right(1);
    }

    let mut evidence = vec![format!("owner: {}", owner.name)];
    let mut oracle_candidates = related_candidates.as_slice();
    // Both the boundary activation and the exact-return witness pair a live
    // assertion with its input. Their indices follow the same candidate order
    // as the public rows. An assertion-site reference alone cannot do this.
    let callback_target = if related.len() > 1
        && matches!(class, ExposureClass::Exposed)
        && static_limit.is_none()
        && let Some(index) = display_observer
            .map(|(index, _, _)| index)
            .or_else(|| {
                predicate_activations
                    .iter()
                    .position(|activation| *activation == TypeScriptPredicateActivation::Witnessed)
            })
            .or(exact_return_observer)
            .or(separating_observer)
        && let Some(row) = related.get(index)
    {
        evidence.push(row.headline_observer_evidence());
        // The text-return reader stops at the first witness. A later
        // unchecked promise assertion must not become its oracle (#22431).
        (refusal.get().is_some()
            || (checks.is_some() && separating_observer == Some(index))
            || argument_witnesses.callback_observer == Some(index))
        .then_some(index)
    } else if callback_runner_unknown
        && class == ExposureClass::StaticUnknown
        && static_limit.is_none()
    {
        // Keep the verification target without naming a live observer.
        argument_witnesses.unconfirmed_callback
    } else {
        None
    };
    // #21728: the card uses the first equally strong row and oracle
    // metadata uses the last. Once all row-indexed decisions are final,
    // keep both on the test whose capture or assertion checks the boundary.
    if let Some(index) = callback_target
        && let Some(target) = related_candidates.get(index)
        && let Some(prefix) = related.get_mut(..=index)
    {
        prefix.rotate_right(1);
        oracle_candidates = std::slice::from_ref(target);
    }
    if let Some(witness) = &loop_count_credit {
        evidence.push(format!(
            "typescript_loop_count_witness: {} ({}:{}, input {}, old {}, new {})",
            witness.test_name,
            normalized_path(&witness.test_file),
            witness.assertion_line,
            witness.input,
            witness.before,
            witness.after
        ));
    }
    if let Some(TsRenderReading::Seen(test, assertion)) = &render_reading
        && matches!(class, ExposureClass::Exposed)
    {
        evidence.push(format!(
            "typescript_render_run: {} ({}:{})",
            test.name,
            normalized_path(&test.file),
            test.evidence_line(assertion)
        ));
    }
    if let Some(witness) = &comparison {
        evidence.push(format!(
            "typescript_direct_comparison: {} ({}, expected {}, old {}, new {})",
            witness.call, witness.assertion, witness.expected, witness.old, witness.new
        ));
    }
    if !probe_shape.specific {
        evidence.push("probe_fact: ambiguous_fallback".to_string());
    }
    // A named static limit, or any change-specific limitation (inputs that
    // give both versions the same value, an unpinned arm, an unread field
    // write) keeps its own reading; only the plain strong-but-untied weak
    // finding, whose sole missing line is still the generic one, carries the
    // marker.
    if let Some(reason) = untied_strong_oracle
        && class == ExposureClass::WeaklyExposed
        && static_limit.is_none()
        && generic_boundary_limitation.is_some()
        && missing.first() == generic_boundary_limitation.as_ref()
        && boundary_arm_operand.is_none()
    {
        evidence.push(format!(
            "{}{reason}",
            crate::domain::UNTIED_STRONG_ORACLE_PREFIX
        ));
    }
    if let Some(verdict) = &infection {
        evidence.push(format!(
            "typescript_infection: {} ({})",
            verdict.state.as_str(),
            verdict.shape
        ));
    }
    for discriminator in &missing_discriminators {
        evidence.push(format!("missing_discriminator: {}", discriminator.value));
    }
    // #13827: the literal message a bare `toThrow()` repair may pin, read
    // from both sides of the changed throw. The packet projection offers a
    // message target only when this fact is present. Any removed line that
    // could have thrown (a throw, a rejection, a call) must be the changed
    // throw's own paired old line, whose message the facts already compared:
    // alignment can leave a moved old throw unpaired, a removed helper call
    // can throw a containing message, and another removed throw can fire
    // first on the same input.
    let error_checked_directly = matches!(family, ProbeFamily::ErrorPath)
        && !missing_discriminators.is_empty()
        // Only a test that calls the owner itself: through an exported
        // wrapper (`ModuleEntryCall`) the wrapper's own unchanged throws can
        // fire first with a message that contains the pinned one.
        && !related_candidates.is_empty()
        && related_candidates.iter().all(|candidate| {
            matches!(
                candidate.relation,
                TypeScriptRelationKind::DirectOwnerCall
                    | TypeScriptRelationKind::ImportAliasOwnerCall
                    | TypeScriptRelationKind::ImportedOwnerCall
                    | TypeScriptRelationKind::ReExportChainFollowed
            )
        });
    // #22005: toThrow(Parent) also accepts an instance of Child. Match
    // the bare target in the packet projection. Other broad errors such
    // as assert.throws do not use these facts.
    if matches!(family, ProbeFamily::ErrorPath)
        && related.iter().any(|test| {
            test.oracle_kind == OracleKind::BroadError
                && test.oracle.as_deref().is_some_and(|oracle| {
                    oracle.contains(".toThrow()") || oracle.contains(".toThrowError()")
                })
        })
        && let Some(old) = old_line_text
        && let Some(target) = missing_discriminators.first()
        && let Some((class, message)) = error_facts.class_accepting_old_throw(
            owner,
            reexport_index,
            (old, line_text),
            &target.value,
            sources
                .filter(|_| error_checked_directly && context.single_line_replacement)
                .and_then(|files| files.get(file))
                .map(String::as_str),
        )
    {
        evidence.push(format!("typescript_error_class_accepts_old: {class}"));
        if let Some(message) = message {
            evidence.push(format!("typescript_error_message_pin: {message}"));
        }
    }
    if error_checked_directly
        && context
            .removed_throw_candidates
            .iter()
            .all(|removed| old_line_text.is_some_and(|old| old.trim() == removed))
        && let Some(message) = error_facts.pinnable_generic_error_message()
    {
        evidence.push(format!("typescript_error_message_pin: {message}"));
    }
    // #22006: a class swap that the related tests see only by its message. No
    // other line of the owner changed, so the call runs this `throw` on both
    // sides.
    if error_checked_directly
        && context.single_owner_replacement
        && !context.owner_brace_structure_changed
        && context.removed_lines_keep_names
        && let Some((old_class, class)) = error_facts.swapped_builtin_class()
        && let Some(sources) = sources
        && let Some(owner_source) = sources.get(file)
        && !related_candidates.iter().any(|candidate| {
            candidate.relation == TypeScriptRelationKind::ReExportChainFollowed
                && super::throw_reach::re_export_changed(file, &context.changed_paths, sources)
        })
        && message_checks_run_throw(
            related_candidates,
            sources,
            &super::throw_reach::ChangedThrow {
                owner,
                source: owner_source,
                line,
                class,
                old_class,
            },
        )
    {
        evidence.push(format!("typescript_error_class_pin: {class}"));
    }
    // The call input that hits the named predicate boundary, when the owner's
    // module pins it statically (parameter read-only, literal or single
    // immutable integer module `const`), or both sides are read-only owner
    // parameters (#4759). The repair-packet projection uses it in place of
    // an observed input that does not reach the boundary.
    if !missing_discriminators.is_empty()
        && let Some(fact) = boundary_fact.unwrap_or_else(|| {
            // Full changed source line, as above: the narrowed label text
            // cannot pass the module gates (#10399 sweep review).
            adjust_fact(ts_boundary_fact_for_change(
                &probe_shape,
                line,
                line_text,
                owner,
                workspace_root,
            ))
        })
    {
        evidence.push(fact.evidence_line());
    }
    // #22276: without a boundary-input fact, no call is shown to carry the input
    // named beside the operator.
    if !missing_discriminators.is_empty()
        && operator_differs.is_some()
        && !evidence
            .iter()
            .any(|line| line.starts_with("typescript_boundary_input: "))
        && let Some(subject) = changed_constant
            .as_ref()
            .and_then(TsChangedConstant::subject)
    {
        evidence.push(format!("typescript_boundary_unconfirmed: {subject}"));
    }
    if probe_shape.family == ProbeFamily::Predicate
        && context.single_line_replacement
        && let [missing] = missing_discriminators.as_slice()
        && let Some(old) = old_line_text
        && let Some(keyword) = ts_boundary_keyword_for_change(
            line,
            line_text,
            old,
            &missing.value,
            owner,
            workspace_root,
        )
    {
        evidence.push(keyword);
    }
    if !missing_discriminators.is_empty()
        && let Some(strictness) = changed_constant
            .as_ref()
            .and_then(|change| change.strictness_evidence())
    {
        evidence.push(strictness);
    }
    if let Some(oracle) = &mock_payload_oracle {
        evidence.push(format!("mock_payload_evidence: {oracle}"));
    }
    for fact in &bun_array_buffer_facts {
        evidence.push(fact.evidence_line());
    }
    for hint in &bun_bridge_hints {
        evidence.extend(hint.typescript_path_bridge_evidence_lines());
    }
    if let Some(limit) = &static_limit {
        evidence.extend(limit.evidence.iter().cloned());
    }
    // Emit additive named limitation evidence lines (RIPR-SPEC-0085 §PR4/PR6).
    // These lines are ADDITIVE — they do not change any existing field value.
    // `alias_gap` fires on the always-on alias-gap disclosure
    // (RIPR-SPEC-0099): non-relative name-matched imports that were not credited.
    for named_limit in named_limitations_from_static
        .iter()
        .chain(named_limitations_from_oracle.iter())
        .chain(named_limitations_from_derived_operand.iter())
        .chain(named_limitations_from_ownership.iter())
        .chain(alias_gap.iter().map(|gap| &gap.limitation))
        .chain(named_limitations_from_spy.iter())
        .chain(object_member_gate.iter().map(|gate| &gate.limitation))
        .chain(named_limitations_from_relative_import.iter())
        .chain(named_limitations_from_listed_field.iter())
    {
        evidence.extend(named_limit.evidence_lines());
    }
    // Keep the assertion and any repair binding it supplied together.
    // The exposed guard below can select a different assertion.
    let assertion_evidence_start = evidence.len();
    // The packet projection must not read a call argument as the value of a
    // local the owner computes (#20482).
    if class == ExposureClass::WeaklyExposed
        && let Some(comparison) = &boundary_on_local
    {
        evidence.push(comparison.evidence_line());
        if comparison.is_computed_local() {
            evidence.extend(super::local_boundary_operand::readable_checks_line(
                &ts_readable_exact_checks(owner, related_candidates, alias_map, workspace_root),
            ));
        }
    }
    // Select metadata after identifying the callback assertion. All other
    // findings keep the strongest eligible assertion across candidates
    // (RIPR-SPEC-0085 §PR5).
    let mut oracle_metadata_lines: Vec<String> = collect_oracle_metadata_evidence_lines(
        &probe_shape.family,
        oracle_candidates,
        owner,
        reexport_index,
        sources,
        alias_map,
        workspace_root,
    );
    let boundary_may_reject = !oracle_metadata_lines.is_empty()
        && probe_shape.family == ProbeFamily::Predicate
        && super::pending_promise_guard::boundary_call_may_reject(owner, line, sources);
    if boundary_may_reject {
        oracle_metadata_lines.push("typescript_repair_boundary_result: may_reject".to_string());
    }
    // RIPR-SPEC-0243 rule 9c (#21887): asking for an exact value where the call
    // may reject sends a reader after a test that cannot pass.
    let recommended = if boundary_may_reject && class == ExposureClass::WeaklyExposed {
        super::pending_promise_guard::ts_may_reject_next_step(owner)
    } else {
        recommended
    };
    evidence.extend(oracle_metadata_lines);
    if let Some((index, test, assertion)) = display_observer
        && class == ExposureClass::Exposed
    {
        // The card and the oracle must both name the assertion that
        // separates the results. Other evidence, including the promise
        // boundary marker, is independent of this assertion selection.
        if let Some(prefix) = related.get_mut(..=index) {
            prefix.rotate_right(1);
        }
        // Drop the complete default selection, including the callable
        // and witness from a different, equally strong assertion.
        evidence.truncate(assertion_evidence_start);
        evidence.extend(oracle_metadata_evidence_lines(
            assertion,
            &test.file,
            test.evidence_line(assertion),
        ));
        if boundary_may_reject {
            evidence.push("typescript_repair_boundary_result: may_reject".to_string());
        }
    }
    evidence.extend(actionability.evidence(typescript_raw_evidence_ref(
        file,
        line,
        Some(owner),
        &probe.id.0,
    )));
    for candidate in related_candidates
        .iter()
        .filter(|candidate| candidate.relation.is_uncertain())
    {
        evidence.push(format!(
            "related_test_relation: {} ({})",
            candidate.relation.as_str(),
            candidate.test.name
        ));
        if candidate.relation == TypeScriptRelationKind::UnresolvedDefaultObjectCall {
            evidence.push(format!(
                "test `{}` calls a property bound to the changed function in the default export. Other uses of the object leave the called implementation unresolved",
                candidate.test.name
            ));
        }
        if candidate.relation == TypeScriptRelationKind::PackageBuildSource {
            evidence.push(format!(
                "test `{}` calls the package through its build entry. RIPR found one tracked source candidate for this entry. The loaded bundle is unverified",
                candidate.test.name
            ));
        }
        evidence.push(format!(
            "related_test_uncertain: {} ({})",
            candidate.relation.as_str(),
            candidate.test.name
        ));
    }
    // No recognized assertion is not the same as no assertion: an
    // oracle-eligible related test without one says which it is (#5524).
    for candidate in related_candidates.iter().filter(|candidate| {
        candidate.relation.uses_oracle()
            && candidate.test.assertion_admission != TypeScriptAssertionAdmission::Recognized
    }) {
        evidence.push(format!(
            "test_assertion_admission: {} ({})",
            candidate.test.assertion_admission.as_str(),
            candidate.test.name
        ));
    }
    // A row whose family-relevant assertion carries a different strength than
    // the strength-only pick says so (#5525). The repair-packet projection
    // reads this disclosure and keeps the finding non-delegatable: its target
    // row and inferred verify command are chosen by row strength, so a moved
    // row must never make a card newly agent-packet eligible (RIPR-SPEC-0224).
    for row in row_evidence
        .iter()
        .filter(|row| candidate_observes_owner_call(&row.candidate))
    {
        if let Some(moved) = row.projection_move {
            evidence.push(format!(
                "typescript_assertion_selection: {} ({})",
                moved.evidence_value(&probe_shape.family),
                row.candidate.test.name
            ));
        }
    }
    // Resolved from the probe's own delta evidence (#3281) before the probe
    // moves into the finding: TypeScript probes are seeded from head-side
    // added lines.
    let source_currentness = crate::domain::SourceCurrentness::from_probe_delta(
        probe.before.as_deref(),
        probe.after.as_deref(),
    );
    Some(Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        id: probe.id.0.clone(),
        canonical_gap: None,
        probe,
        class,
        ripr: RiprEvidence {
            reach,
            infect,
            propagate,
            reveal: RevealEvidence {
                observe,
                discriminate,
            },
        },
        confidence: confidence_value,
        confidence_basis,
        evidence,
        missing,
        flow_sinks: flow_sink.into_iter().collect(),
        activation: ActivationEvidence {
            observed_values: Vec::new(),
            missing_discriminators,
        },
        stop_reasons: if named_member_reach_unknown {
            vec![StopReason::TransitiveReachUnresolved]
        } else if infection_unknown_class {
            vec![StopReason::InfectionEvidenceUnknown]
        } else if static_unknown_by_mock || prototype_written_unknown {
            vec![StopReason::StaticProbeUnknown]
        } else if private_reach_unknown || unresolved_default_object {
            vec![StopReason::TransitiveReachUnresolved]
        } else if unresolved_callback_unknown || loop_count_unknown || unread_check.is_some() {
            vec![StopReason::GapEvidenceUnresolved]
        } else if entry_reach_unknown {
            vec![StopReason::PropagationEvidenceUnknown]
        } else {
            Vec::new()
        },
        related_tests_matched_total: None,
        related_tests: related,
        recommended_next_step: Some(recommended),
        language: Some(output_language_for(file)),
        language_status: Some(LanguageStatus::Preview),
        owner_kind: Some(owner.owner_kind),
        static_limit_kind: static_limit.map(|limit| limit.kind),
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        // Resolved above, before the probe moved into the finding (#3281).
        source_currentness,
        base_line: None,
        base_file: None,
    })
}

/// Infection the classifier could state for a change (#10704).
struct TsInfectionVerdict {
    state: StageState,
    shape: &'static str,
    summary: String,
}

/// The ladder's verdict fields a post-ladder rule may rewrite.
struct TsLadderVerdict {
    class: ExposureClass,
    observe_state: StageState,
    discriminate_state: StageState,
    missing: Vec<String>,
    /// A post-ladder rule's own next step, used when no static limit names
    /// one; `None` keeps the shared selection.
    next_step: Option<String>,
    /// A post-ladder rule withdrew the credit because no tested input
    /// activates the change (#17417); no changed-value target shape is safe.
    input_not_shown: bool,
}

/// Reads `verdict` as unknown and names the tested callers before its own
/// missing line.
fn ts_leave_to_tested_callers(verdict: &mut TsLadderVerdict, owner: &str, callers: &[String]) {
    verdict.class = ExposureClass::StaticUnknown;
    verdict.observe_state = StageState::Unknown;
    verdict.discriminate_state = StageState::Unknown;
    verdict.missing = vec![ts_tested_caller_summary(
        owner,
        callers,
        verdict.missing.first().map_or("", String::as_str),
    )];
}

/// What the post-ladder rules read besides the verdict.
struct TsPostLadderContext<'a> {
    /// A related test records the literal default the change adds.
    new_default_seen: bool,
    single_line_replacement: bool,
    /// #22434: the old file has no function this owner could have been, so
    /// every line of it, its guards included, is new: no old side exists on
    /// which a test could have run past an earlier exit.
    owner_is_new: bool,
    /// #21009: an exact assertion can pass on one version only, so a tested
    /// input tells the versions apart.
    versions_separated: bool,
    /// One aligned replacement in the owner; see `OwnerLineContext`.
    single_owner_replacement: bool,
    /// Every parsed test, so a file-level reader can blank its test bodies.
    all_tests: &'a [TypeScriptTest],
    /// The changed line's number in the owner's file.
    line: usize,
    probe_shape: &'a TypeScriptProbeShape,
    line_text: &'a str,
    old_line_text: Option<&'a str>,
    owner: &'a TypeScriptOwner,
    candidates: &'a [TypeScriptRelatedCandidate<'a>],
    ladder: Rule8LadderFacts<'a>,
    mock_paths: &'a [String],
    reexport_index: &'a ReExportIndex,
    alias_map: Option<&'a TsAliasMap>,
    workspace_root: Option<&'a Path>,
    handwritten_files: &'a [String],
    /// #21917: the response members the related tests read, when only the
    /// body of the returned `Response` changed and no test reads it.
    body_free_members: Option<&'a str>,
    ref_write: Option<&'a RefWriteFacts<'a>>,
    /// The files' text, to look for a use of the owner outside the judged
    /// assertions. Not read beside a tested caller, whose rule asks after these.
    sources_for_other_uses: OtherUseSources<'a>,
}

/// The files' text for a rule that stands back where a tested caller may notice
/// the edit. The callers are looked up last: that is the costly part (#22007).
struct OtherUseSources<'a> {
    sources: Option<&'a std::collections::HashMap<PathBuf, String>>,
    callers_may_notice: &'a dyn Fn() -> bool,
}

impl<'a> OtherUseSources<'a> {
    /// Whether `found` holds for the files' text and no tested caller may
    /// notice the edit.
    fn is_some_and(
        &self,
        found: impl FnOnce(&'a std::collections::HashMap<PathBuf, String>) -> bool,
    ) -> bool {
        self.sources.is_some_and(found) && !(self.callers_may_notice)()
    }
}

/// Missing-evidence line for an edit the owner's own tests do not notice,
/// while tests of the functions that call the owner might. `gap` is the line
/// that says why the owner's own tests do not.
fn ts_tested_caller_summary(owner: &str, callers: &[String], gap: &str) -> String {
    const NAMED: usize = 3;
    let named: Vec<String> = callers
        .iter()
        .take(NAMED)
        .map(|caller| format!("`{caller}`"))
        .collect();
    // The callers of other modules were too many to follow (#13592).
    if named.is_empty() {
        return format!(
            "More than {MAX_CROSS_MODULE_ENTRIES} functions of other modules call `{owner}`, and ripr did not check whether tests of them notice the change, so it is not established either way. For the tests that call `{owner}` itself: {gap}"
        );
    }
    let through = match callers.len().saturating_sub(NAMED) {
        0 => named.join(", "),
        more => format!("{} and {more} more", named.join(", ")),
    };
    format!(
        "Other tests reach `{owner}` through its callers ({through}), and static evidence cannot confirm whether they notice the change, so it is not established either way. For the tests that call `{owner}` itself: {gap}"
    )
}

/// Rules that re-read the ladder verdict, in order:
/// - RIPR-SPEC-0246 rule 1: an `exposed` result whose change only swaps a
///   returned object for a copy of itself (or back) reads `weakly_exposed`
///   unless a related test pins identity, because a structural matcher
///   passes on both versions.
/// - RIPR-SPEC-0243 rule 8: an `exposed` result whose exposing test files all
///   mock a module the changed line calls reads `static_unknown`, because the
///   mock can replace the changed value before any assertion sees it.
/// - RIPR-SPEC-0246 rule 3: an `exposed` value-seam result whose change
///   only sets or drops one literal field after spreading a parameter reads
///   `weakly_exposed` when observed owner calls exist and none passes an
///   input shown to lack the field or hold another value there.
/// - #8569: an `exposed` result whose changed line sits under an `if` arm
///   that every related test call provably leaves untaken reads
///   `weakly_exposed`, because the line never runs under the tests.
/// - RIPR-SPEC-0246 rule 6: an `exposed` result whose changed line sits in a
///   `catch` arm that no related test can make run reads `weakly_exposed`.
/// - #17417: an `exposed` value-seam result whose change only adds a string
///   element to a searched array literal or appends a `.replace(...)` call
///   reads `weakly_exposed` unless a related owner call shows an input the
///   added alternative matches.
/// - #22428: an `exposed` result whose change only makes a returned
///   `a == b` of two parameters strict or loose reads `weakly_exposed` unless
///   an observed call passes a loosely-but-not-strictly equal literal pair.
/// - #16969: an `exposed` value-seam result whose change only adds or drops
///   one `&&` / `||` operand reads `weakly_exposed` unless an observed owner
///   call's literal arguments make the old and new expression differ.
/// - RIPR-SPEC-0248 rule 1: an `exposed` value-seam result whose change
///   only adds or drops one additive term reads `weakly_exposed` unless an
///   observed owner call folds the term to a non-zero number.
fn ts_apply_post_ladder_rules(
    verdict: &mut TsLadderVerdict,
    static_limit: &mut Option<TypeScriptStaticLimit>,
    context: &TsPostLadderContext<'_>,
) {
    if !matches!(verdict.class, ExposureClass::Exposed) {
        return;
    }
    // RIPR-SPEC-0247 rule 7: the recorded call shows that the line ran with an
    // input the change needs, which is what every rule below asks for.
    if context.new_default_seen {
        return;
    }
    // #20152: a changed line in a callback the tested inputs never run. It
    // goes first: the other rules would ask for an input that changes a value
    // inside code that did not execute. A test that calls the owner through a
    // helper of its file (`const run = (i) => f(i, 1)`) may run the callback.
    if let Some(shown) = ts_callback_unrun(context)
        && !context.sources_for_other_uses.is_some_and(|sources| {
            unseen_change::ts_another_use_may_notice(
                context.owner,
                context.candidates,
                sources,
                context.alias_map,
            )
        })
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![shown.missing(&context.owner.name)];
        // An assertion shaped like the tested call would not run it either.
        verdict.input_not_shown = true;
        return;
    }
    if let Some(subject) = context
        .old_line_text
        .and_then(|old| ts_identity_copy_subject(old, context.line_text))
        && !ts_candidates_pin_identity(context.candidates, &context.owner.name)
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![format!(
            "The change to `{}` only replaces the returned `{subject}` with a copy of itself (or a copy with the original); structural matchers such as `toEqual` and `deepEqual` pass on both. Add an identity assertion such as `expect(result).toBe(input)` or `assert.strictEqual(result, input)`.",
            context.owner.name
        )];
        return;
    }
    // A module scalar constant a test compares to the very literal the edit
    // wrote: the test passes on the edited value, so no assertion notices it.
    if let Some(literal) = super::probe_shape::module_scalar_constant_literal(context.line_text)
        && ts_candidates_expect_literal(context.candidates, &context.owner.name, literal)
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![format!(
            "The change sets `{}` to `{literal}`, and a related test already expects that value, so it passes on the edit. Assert a value the edit changes, or pin the previous value.",
            context.owner.name
        )];
        return;
    }
    if let Some(callee) = ts_rule8_mocked_changed_callee(
        context.probe_shape,
        context.line_text,
        context.owner,
        context.candidates,
        context.ladder,
        context.alias_map,
        context.workspace_root,
    ) {
        let limit = match static_limit {
            Some(limit) if limit.kind == StaticLimitKind::MockedModule => static_limit.take(),
            _ => mocked_module_limit(context.mock_paths),
        };
        if let Some(mut limit) = limit {
            limit.evidence.push(callee.evidence_line());
            *static_limit = Some(limit);
            verdict.class = ExposureClass::StaticUnknown;
            verdict.observe_state = StageState::Unknown;
            verdict.discriminate_state = StageState::Unknown;
            verdict.missing = vec![callee.missing_summary(&context.owner.name)];
            return;
        }
    }
    // #8569: a changed line under an `if` arm no related test call enters.
    if !matches!(context.probe_shape.family, ProbeFamily::Predicate)
        && let Some(guard) = ts_unentered_guard(context)
            .or_else(|| ts_unentered_returned_method(context))
            .or_else(|| ts_unrendered_jsx_arm(context))
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![guard.missing(&context.owner.name)];
        return;
    }
    // #20152 case 1: a loop body that only scales the loop variable into
    // an accumulator changes the returned total only when the tested
    // elements do not sum to zero (`sum([0])`: `0 * 2 === 0 * 3`).
    if context.single_line_replacement
        && matches!(context.probe_shape.family, ProbeFamily::ReturnValue)
        && let Some(old) = context.old_line_text
        && let Some(source) = context.owner.source_text.as_deref()
        && let Some(scale) = super::loop_scale_guard::loop_scale_change(
            source,
            context.owner.start_line,
            context.line,
            old,
            context.line_text,
            &context.owner.params,
        )
        && let Some(observed_calls) = ts_loop_scale_observed(context, &scale)
    {
        let observed = observed_calls.join(", ");
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![format!(
            "The change to `{}` only changes `{}` from `{} * {}` to `{} * {}` in the loop over `{}`, and every related test call passes an array whose scaled elements sum to the same `{}` on both versions: observed `{}` calls: {}. The returned value is the same, so no assertion can observe it. Add a case whose array elements do not sum to zero.",
            context.owner.name,
            scale.accumulator,
            scale.variable,
            scale.old_factor,
            scale.variable,
            scale.new_factor,
            scale.iterable,
            scale.accumulator,
            context.owner.name,
            observed
        )];
        return;
    }
    // #15393: a changed default parameter value no related call lets apply.
    if let Some(unused) = ts_unused_default(context) {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![ts_unused_default_missing(&context.owner.name, &unused)];
        return;
    }
    // RIPR-SPEC-0243 rule 24a (#21917): a changed response body and tests that
    // compare only its status.
    if let Some(members) = context.body_free_members {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![format!(
            "The change to `{0}` only changes the body of the `Response` it returns, and the related tests compare only {members} of it, which the body does not feed. Compare the body too, for example with `await response.text()` or `await response.json()`.",
            context.owner.name
        )];
        return;
    }
    // RIPR-SPEC-0246 rule 6: a changed line in a `catch` arm no related test
    // can make run.
    if ts_catch_arm_unreached(context) {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![format!(
            "The change to `{}` sits inside a `catch` arm, and no related test file shows a throwing or rejecting signal, so the catch arm is never exercised by the related tests. The changed line never runs under the tests, so no assertion can observe it. Add a test whose call throws or rejects.",
            context.owner.name
        )];
        return;
    }
    // #13726: a condition replaced by `true` or `false` changes behavior
    // only for an input on which it was the other value, so an exact
    // assertion on any other input passes on both versions (the ufo
    // `typeof value === "string" ? ... : ...` equivalent mutant). The same
    // old-versus-new evaluation as #16969 is the only witness. Every family
    // is read, not only value seams: the edit changes which code runs, so an
    // input on the other side is needed however the result is observed.
    // A getter is left to the getter-query reader (#18612): its inputs are
    // receiver state, and a getter call takes no literal argument, so the
    // witness below could never credit one.
    if context.owner.method_kind != TypeScriptMethodKind::Getter
        && let Some(old) = context.old_line_text
        && let Some(collapsed) = ts_collapsed_condition(old, context.line_text)
        && !context.versions_separated
        && !ts_return_change_witnessed(context, old, |old_expression, new_expression, arguments| {
            literal_eval::return_expressions_agree(
                &context.owner.file,
                old_expression,
                new_expression,
                &context.owner.params,
                arguments,
            ) == Some(false)
        })
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![collapsed.limitation(&context.owner.name)];
        return;
    }
    // #17777: a changed line in a `catch` arm that guards only
    // `JSON.parse(param)`, where every related owner call passes valid JSON.
    if let Some(param) = ts_catch_arm_json_parse_unreached(context) {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![format!(
            "The change to `{}` sits inside a `catch` arm that runs only when `JSON.parse({param})` throws, and every related test call passes valid JSON for `{param}`, so the catch arm is never exercised by the related tests. The changed line never runs under the tests, so no assertion can observe it. Add a test that passes text that is not JSON.",
            context.owner.name
        )];
        return;
    }
    // #18457: a changed line inside a closure the owner only hands to a call
    // that need not invoke it runs only if that callee calls it, which ripr
    // does not establish.
    if let Some(passed) = ts_passed_closure(context) {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        let Some(callee) = passed.callee else {
            verdict.missing = vec![format!(
                "The change to `{}` sits inside {}, which nothing in `{}` uses, so no call of `{}` runs the changed line. Use it or delete it, then assert on what it produces.",
                context.owner.name, passed.closure, context.owner.name, context.owner.name
            )];
            return;
        };
        verdict.missing = vec![format!(
            "The change to `{}` sits inside {} that `{}` hands to `{}`, and ripr did not establish that `{}` calls it under the related tests. The assertion can pass without the changed line running. Add a test in which `{}` runs it, and assert on what it produces.",
            context.owner.name, passed.closure, context.owner.name, callee, callee, callee
        )];
        return;
    }
    // #20694: an edit whose only effect is a member of the owner's result
    // that no related test with an exact assertion names.
    if let Some(scope) = ts_unread_returned_member(context) {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![scope.missing(&context.owner.name)];
        return;
    }
    // A value seam only: an error message, a mock payload or a state write
    // is observed by matchers the fold cannot read, and demoting it would
    // ask for a repair the test does not need.
    if !matches!(
        context.probe_shape.family,
        ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction | ProbeFamily::Predicate
    ) {
        return;
    }
    if let Some(change) = context
        .old_line_text
        .and_then(|old| SpreadOverride::read(old, context.line_text))
        && let Some(reason) = ts_spread_override_unseen(
            &change,
            context.owner,
            context.candidates,
            context.alias_map,
            context.workspace_root,
        )
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![format!(
            "The change to `{}` only sets or drops `{}: {}` after spreading `{}`, and {reason}. Add a case whose `{}` lacks `{}` or holds another value there.",
            context.owner.name,
            change.key,
            change.literal,
            change.subject,
            change.subject,
            change.key
        )];
        return;
    }
    // RIPR-SPEC-0248 rule 2: a rounding-function swap no tested input tells
    // apart, or a rounding call added or removed around an unchanged operand
    // (#17778).
    if let Some(swap) = context.old_line_text.and_then(|old| {
        ts_rounding_swap(old, context.line_text)
            .or_else(|| ts_rounding_wrap(old, context.line_text))
    }) {
        let reason = match ts_rounding_witness(
            &swap,
            context.owner,
            context.candidates,
            context.all_tests,
            context.alias_map,
            context.workspace_root,
        ) {
            RoundingWitness::Discriminates => None,
            RoundingWitness::AllWhole => Some(
                "the related tests only pass inputs whose pre-rounding value is whole, so the rounding mode is not discriminated",
            ),
            RoundingWitness::SameResult => Some(
                "the related tests only pass inputs whose pre-rounding value rounds the same way under both functions, so the rounding mode is not discriminated",
            ),
        };
        if let Some(reason) = reason {
            verdict.class = ExposureClass::WeaklyExposed;
            verdict.discriminate_state = StageState::Weak;
            let edit = if swap.old_function == ROUNDING_IDENTITY {
                format!("wraps `{}` in `Math.{}`", swap.operand, swap.new_function)
            } else if swap.new_function == ROUNDING_IDENTITY {
                format!(
                    "removes the `Math.{}` call around `{}`",
                    swap.old_function, swap.operand
                )
            } else {
                format!(
                    "swaps `Math.{}` for `Math.{}` on `{}`",
                    swap.old_function, swap.new_function, swap.operand
                )
            };
            verdict.missing = vec![format!(
                "The change to `{}` only {edit}, and {reason}. Add a case whose input makes the pre-rounding value fractional.",
                context.owner.name
            )];
            return;
        }
    }
    // RIPR-SPEC-0246 rule 11: a ternary-condition comparison edit no tested
    // input tells apart.
    if matches!(context.probe_shape.family, ProbeFamily::ReturnValue)
        && let Some(edit) = context
            .old_line_text
            .and_then(|old| ts_comparison_edit(old, context.line_text))
        && ts_comparison_witness(
            &edit,
            context.single_line_replacement,
            context.owner,
            context.candidates,
            context.all_tests,
            context.alias_map,
            context.workspace_root,
        ) == ComparisonWitness::SameOutcome
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![edit.limitation(&context.owner.name)];
        return;
    }
    // #17885: the same holds for a comparison written as a whole operand of
    // a returned expression or a field value (`return ok && a >= 1`,
    // `ok: a >= 18,`).
    if matches!(
        context.probe_shape.family,
        ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction
    ) && let Some(edit) = context
        .old_line_text
        .and_then(|old| ts_operand_comparison_edit(old, context.line_text))
        && ts_comparison_witness(
            &edit,
            context.single_line_replacement,
            context.owner,
            context.candidates,
            context.all_tests,
            context.alias_map,
            context.workspace_root,
        ) == ComparisonWitness::SameOutcome
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![edit.limitation(&context.owner.name)];
        return;
    }
    // #19444: and for a comparison that opens a continuation line, where the
    // line above shows it is still a whole operand (`return ready &&` above,
    // `a > 60;` changed).
    if matches!(
        context.probe_shape.family,
        ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction
    ) && let Some(edit) = context.old_line_text.and_then(|old| {
        ts_continued_operand_comparison_edit_at(
            context.line,
            old,
            context.line_text,
            context.owner,
            context.workspace_root,
        )
    }) && ts_comparison_witness(
        &edit,
        context.single_line_replacement,
        context.owner,
        context.candidates,
        context.all_tests,
        context.alias_map,
        context.workspace_root,
    ) == ComparisonWitness::SameOutcome
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![edit.limitation(&context.owner.name)];
        return;
    }
    if matches!(context.probe_shape.family, ProbeFamily::ReturnValue)
        && let Some(change) = ts_neutral_operand_change(context.line_text)
        && context
            .old_line_text
            .is_some_and(|old| ts_identity_hides_edit(old, context.line_text))
        && ts_neutral_operand_hides(&change, context)
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![format!(
            "The change to `{}` is `{}` on `{}`, and every tested call passes `{}` for `{}`, so the inverse operator returns the same value. Add a case where `{}` is not `{}`.",
            context.owner.name,
            change.operator,
            change.parameter,
            change.neutral,
            change.parameter,
            change.parameter,
            change.neutral
        )];
        return;
    }
    if matches!(
        context.probe_shape.family,
        ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction
    ) && let Some(key) = ts_clone_hides_symbol_key(context)
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![format!(
            "The change to `{}` edits the value of the symbol-keyed property `[{key}]`, and every related assertion observes `{}` through `structuredClone(...)`, which does not copy symbol-keyed properties, so no related assertion can see that value. Assert the result without cloning it, or read `result[{key}]` directly.",
            context.owner.name, context.owner.name
        )];
        verdict.next_step = Some(format!(
            "TypeScript preview advisory: the related test compares a `structuredClone(...)` copy of the result, which leaves out the symbol-keyed property `[{key}]`; assert the uncloned result of `{}` or read `[{key}]` from it with an exact-value assertion. No actionable repair packet is emitted.",
            context.owner.name
        ));
        return;
    }
    if matches!(
        context.probe_shape.family,
        ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction
    ) && ts_assertions_only_relate_owner_calls(context)
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![format!(
            "Every assertion that observes `{}` compares one `{}(...)` call with another, so a constant return value satisfies it. Add an assertion against an independent expected value.",
            context.owner.name, context.owner.name
        )];
        return;
    }
    if let Some(change) = context
        .old_line_text
        .and_then(|old| NullishChainChange::read(old, context.line_text, &context.owner.params))
        && ts_observed_inputs_miss_nullish_change(
            Some(context.line_text),
            &change,
            context.owner,
            context.candidates,
            context.alias_map,
            context.workspace_root,
        )
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![format!(
            "The change to `{}` only edits a fallback operand of a `??` chain, and no related test passes an input that reaches the changed operand: every tested `{}` either decides the result at an earlier operand or reads the same value in both versions. Add a case whose earlier operands are nullish and whose changed operand holds a value.",
            context.owner.name, change.subject
        )];
        return;
    }
    // #17417: an added array-search element or appended replace call
    // changes the result only for an input it matches.
    if let Some(added) = context
        .old_line_text
        .and_then(|old| ts_added_alternative(old, context.line_text))
        && !ts_added_alternative_witnessed(
            &added,
            context.owner,
            context.candidates,
            context.alias_map,
            context.workspace_root,
        )
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![added.limitation(&context.owner.name)];
        verdict.input_not_shown = true;
        return;
    }
    // #22428: a returned `a == b` made strict or loose agrees on every pair
    // but a loosely-and-not-strictly equal one; credit needs a call with such
    // a pair.
    if let Some(old) = context.old_line_text
        && let Some((old_expression, new_expression)) =
            ts_changed_whole_return_expressions(context, old).or_else(|| {
                // The whole-return reader refuses a body that rewrites a
                // parameter; the one-line `return` still names the swap, and
                // the witness below then credits no call.
                Some((
                    super::strictness_pair::returned_expression(old)?.to_owned(),
                    super::strictness_pair::returned_expression(context.line_text)?.to_owned(),
                ))
            })
        && let Some(pair) = super::strictness_pair::StrictnessPair::read(
            &ts_erase_type_only_syntax(&old_expression),
            &ts_erase_type_only_syntax(&new_expression),
            &context.owner.params,
        )
        && !ts_return_change_witnessed(context, old, |_, _, arguments| {
            // A body that rewrites a compared parameter first
            // (`a = String(a)`) compares other values than the call's.
            let rewritten = context.owner.source_text.as_deref().is_none_or(|source| {
                pair.operands()
                    .iter()
                    .any(|param| identifier_written_in(source, param))
            });
            !rewritten && pair.call_separates(&context.owner.params, arguments)
        })
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![pair.limitation(&context.owner.name)];
        return;
    }
    // #16969: one `&&` / `||` operand added or dropped. A literal fallback
    // (`|| ''`) is not read here and stays with the #15285 input-class rule;
    // a fallback that names something (`|| b`) also needs `b` to differ from
    // the falsy operand, which a falsy input alone does not show.
    if let Some(old) = context.old_line_text
        && let Some(dropped) = ts_dropped_boolean_operand(old, context.line_text)
        && !ts_return_change_witnessed(context, old, |old_expression, new_expression, arguments| {
            // #18980: type-only syntax has no runtime effect; erase it so
            // the evaluator reads `x as string` and `x!` as `x`.
            literal_eval::return_expressions_agree(
                &context.owner.file,
                &ts_erase_type_only_syntax(old_expression),
                &ts_erase_type_only_syntax(new_expression),
                &context.owner.params,
                arguments,
            ) == Some(false)
        })
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        verdict.missing = vec![dropped.limitation(&context.owner.name)];
        return;
    }
    // #17759: a conditional collapsed to one arm needs a tested input that
    // selects the removed arm.
    if let Some(old) = context.old_line_text
        && let Some(collapsed) = ts_collapsed_ternary(old, context.line_text)
        && !ts_return_change_witnessed(context, old, |old_expression, _, arguments| {
            ts_collapsed_arm_witnessed(&collapsed, old_expression, context.owner, arguments)
        })
    {
        verdict.class = ExposureClass::WeaklyExposed;
        verdict.discriminate_state = StageState::Weak;
        // #20257: only a change confined to this one line (in the file, or
        // in the owner while every other edit is an aligned replacement
        // outside it) may name the input that selected the dropped arm.
        verdict.missing = vec![if context.single_line_replacement
            || context.single_owner_replacement
        {
            collapsed.limitation(&context.owner.name)
        } else {
            collapsed.limitation_among_other_changes(&context.owner.name)
        }];
        // #20257: the tested input gives the same value on both versions as
        // far as ripr can tell, so a target shape built from its call would
        // repeat a test the user already has.
        verdict.input_not_shown = true;
        verdict.next_step = Some(crate::domain::COLLAPSED_CONDITIONAL_NEXT_STEP.to_string());
        return;
    }
    let Some(term) = context
        .old_line_text
        .and_then(|old| ts_dropped_additive_term(old, context.line_text))
    else {
        return;
    };
    let reason = match ts_dropped_term_witness(
        &term,
        context.owner,
        context.candidates,
        context.alias_map,
        context.workspace_root,
        context.line,
        context.line_text,
    ) {
        // #18872: a non-zero term counts only where the changed sum is the
        // value every observed call returns.
        DroppedTermWitness::NonZero if ts_dropped_term_reaches_result(context) => return,
        DroppedTermWitness::NonZero => {
            "is not shown to reach the asserted value: the changed sum is stored, sits on a path some calls skip, or is passed through another call, so an exact assertion can pass on both versions"
        }
        DroppedTermWitness::EarlyExit => {
            verdict.class = ExposureClass::WeaklyExposed;
            verdict.discriminate_state = StageState::Weak;
            verdict.missing = vec![format!(
                "The change to `{}` only adds or drops the additive term `{term}`, and every tested call that makes it non-zero may leave through a `return` or `throw` before the changed line, so the changed line is not shown to run. Add a case whose input makes `{term}` non-zero and passes the earlier exit.",
                context.owner.name
            )];
            return;
        }
        DroppedTermWitness::Zero => {
            "is 0 for every tested input, so both versions return the same value"
        }
        DroppedTermWitness::Unknown => {
            "is not shown to be non-zero for any tested input, and an exact assertion passes on both versions wherever it is 0"
        }
    };
    verdict.class = ExposureClass::WeaklyExposed;
    verdict.discriminate_state = StageState::Weak;
    verdict.missing = vec![format!(
        "The change to `{}` only adds or drops the additive term `{term}`, which {reason}. Add a case whose input makes `{term}` non-zero.",
        context.owner.name
    )];
}

/// #20152 case 1: the observed owner calls when every one passes an
/// array literal whose scaled totals agree under both factors, read
/// with the same strict enumeration as the #8569 unentered-guard
/// reader (direct relations only, owner-only imports and file names,
/// no helper calls, every owner reference a readable call). Any call
/// this reader cannot sum, and any call whose totals differ, keeps
/// the verdict (`None`).
fn ts_loop_scale_observed(
    context: &TsPostLadderContext<'_>,
    scale: &super::loop_scale_guard::LoopScale,
) -> Option<Vec<String>> {
    if context.candidates.is_empty() {
        return None;
    }
    let owner = context.owner;
    let root = context.workspace_root?;
    // A recursive or re-exported owner can be re-entered with another input.
    if !owner_module_names_owner_once(owner, root)
        && !owner_module_names_owner_once_beside_properties(owner, root, &owner.params)
    {
        return None;
    }
    let mut observed: Vec<String> = Vec::new();
    for candidate in context.candidates {
        if !matches!(
            candidate.relation,
            TypeScriptRelationKind::DirectOwnerCall
                | TypeScriptRelationKind::ImportAliasOwnerCall
                | TypeScriptRelationKind::ImportedOwnerCall
        ) {
            return None;
        }
        let test = candidate.test;
        let names =
            ts_owner_call_names(candidate, owner, context.alias_map, context.workspace_root);
        let receivers = unshadowed_owner_namespace_receivers(
            test,
            owner,
            context.alias_map,
            context.workspace_root,
        );
        let callback = test.body_text.as_str();
        let masked_body = ts_mask_keeping_byte_offsets(callback);
        for import in &test.imports_in_file {
            if context
                .reexport_index
                .is_other_default_spy(test, owner, &import.local)
            {
                continue;
            }
            if import.namespace {
                if !receivers.contains(&import.local) && !is_test_framework_source(&import.source) {
                    return None;
                }
            } else if import.imported.as_deref() == Some(owner.name.as_str())
                || import.local == owner.name
                || (import.imported.as_deref() == Some("default")
                    && names.contains(&import.local.as_str()))
            {
                if !import_source_matches_owner(
                    import,
                    &test.file,
                    owner,
                    context.alias_map,
                    context.workspace_root,
                ) {
                    return None;
                }
            } else if !is_test_framework_source(&import.source) {
                return None;
            }
        }
        let file_names: Vec<&str> = names
            .iter()
            .copied()
            .chain(receivers.iter().map(String::as_str))
            .collect();
        if !test_file_names_owner_only_beside_inert_constants(
            test,
            context.all_tests,
            &file_names,
            root,
        ) {
            return None;
        }
        let allowed: Vec<&str> = names
            .iter()
            .copied()
            .chain(["expect", "assert", "test", "it", "describe"])
            .collect();
        let registration = super::guard_entry_guard::registration_root_as_test(callback);
        let mut spy_handles = context
            .reexport_index
            .other_default_spy_handles(test, owner);
        let allowed_receivers = if spy_handles.is_empty() {
            &receivers
        } else {
            spy_handles.extend_from_slice(&receivers);
            &spy_handles
        };
        if !super::guard_entry_guard::calls_only_allowed(&registration, &allowed, allowed_receivers)
        {
            return None;
        }
        if ["undefined", "NaN", "Infinity"]
            .iter()
            .any(|literal| local_identifier_declared_in_test_body(&test.body_text, literal))
        {
            return None;
        }
        let mut calls = 0usize;
        for name in names {
            let masked_body = super::guard_entry_guard::blank_object_keys(&masked_body, name);
            if local_identifier_declared_in_test_body(&test.body_text, name)
                || !every_owner_reference_is_a_call(&masked_body, name, &receivers)
            {
                return None;
            }
            let owner_calls = owner_call_arguments(callback, name, &receivers);
            if owner_calls.len()
                != super::guard_entry_guard::owner_reference_count(&masked_body, name)
            {
                return None;
            }
            for arguments in owner_calls {
                calls += 1;
                let (old_total, new_total) = scale.totals(&arguments)?;
                // Bit equality: totals fold written decimal literals, so
                // any real difference keeps the credit.
                if old_total.to_bits() != new_total.to_bits() {
                    return None;
                }
                observed.push(format!("`({})`", arguments.join(", ")));
            }
        }
        if calls == 0 {
            return None;
        }
    }
    observed.sort();
    observed.dedup();
    Some(observed)
}

/// #18457: the closure the changed line sits in when the owner only passes
/// it to a call that need not invoke it (`passed_closure_guard`).
fn ts_passed_closure(
    context: &TsPostLadderContext<'_>,
) -> Option<super::passed_closure_guard::PassedClosure> {
    let root = context.workspace_root?;
    if context.candidates.is_empty() {
        return None;
    }
    let owner = context.owner;
    let source =
        super::bounded_read::normalize_crlf(super::read_source_text(&root.join(&owner.file))?);
    super::passed_closure_guard::changed_line_in_passed_closure(
        &owner.file,
        &source,
        (owner.start_line, owner.end_line),
        context.line,
        context.line_text,
    )
}

/// #20694: where the changed line's effect stays, when the owner only returns
/// it and every related test that could witness it demonstrably leaves it
/// unread (`returned_member_effect`). A test whose use of the owner's result
/// cannot be read keeps the verdict.
fn ts_unread_returned_member(
    context: &TsPostLadderContext<'_>,
) -> Option<super::returned_member_effect::EffectScope> {
    use super::returned_member_effect::{
        ChangedText, EffectScope, OwnerPlace, effect_scopes, may_observe_teardown, tested_members,
    };
    let owner = context.owner;
    let root = context.workspace_root?;
    let read = |file: &Path| {
        super::read_source_text(&root.join(file)).map(super::bounded_read::normalize_crlf)
    };
    if owner.owner_kind == OwnerKind::Method {
        return None;
    }
    let source = read(&owner.file)?;
    // `def.code = wrapped` in the class's file, on either side of the edit, puts
    // another function there.
    if owner.owner_kind == OwnerKind::ClassMethod {
        let class = owner.class_name.as_deref()?;
        let old = context.ref_write?.old_source.as_deref()?;
        // An edit that renames the class leaves nothing to look for.
        let renamed = word_occurrences(old, &format!("class {class}")) == 0;
        if renamed
            || [source.as_str(), old]
                .iter()
                .any(|source| super::returned_member_effect::hands_on(source, class))
        {
            return None;
        }
    }
    let witnesses: Vec<_> = context
        .candidates
        .iter()
        .filter(|candidate| {
            candidate.relation.uses_oracle()
                && candidate.test.assertions.iter().any(|assertion| {
                    assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                        || matches!(
                            assertion.oracle_kind,
                            OracleKind::MockExpectation | OracleKind::Snapshot
                        )
                })
        })
        .collect();
    if witnesses.is_empty() {
        return None;
    }
    let place = OwnerPlace {
        file: &owner.file,
        source: &source,
        start_line: owner.start_line,
        end_line: owner.end_line,
        imports: &owner.imports,
    };
    let change = ChangedText {
        line: context.line,
        text: context.line_text,
        old: context.old_line_text,
    };
    // The witnesses call the owner by name. A static method is also reached as
    // `this.code()`, through a subclass or a helper, which only the ref reader
    // looks for.
    if owner.owner_kind == OwnerKind::ClassMethod {
        return ts_unread_ref_write(context, place, change);
    }
    let scopes = effect_scopes(place, change);
    let unread_by = |scope: &EffectScope, candidate: &TypeScriptRelatedCandidate<'_>| {
        let test = candidate.test;
        let Some(test_source) = read(&test.file) else {
            return false;
        };
        let owner_names = ts_owner_names(context, test);
        let (keys, renders) = match scope {
            EffectScope::Teardown { .. } => {
                return !may_observe_teardown(&test_source)
                    && test.imports_in_file.iter().all(|import| {
                        super::returned_member_effect::is_test_library(&import.source)
                            || owner_names.contains(&import.local)
                    });
            }
            EffectScope::ReturnedClosure { keys, .. } => (keys, false),
            EffectScope::ReturnedValue { keys, renders, .. } => (keys, *renders),
            // Read by `ts_unread_ref_write`.
            EffectScope::LaterRead { .. } => return false,
        };
        let Some(members) = tested_members(&test.file, &test.body_text, &owner_names) else {
            return false;
        };
        // Another owner instance, built by a helper or a setup hook, could
        // run the closure or read the value where this test cannot be seen to.
        let reaches_other_code = members.outer_names.iter().any(|name| {
            test.scope_bindings
                .iter()
                .any(|binding| binding.name == *name)
                || test.imports_in_file.iter().any(|import| {
                    import.local == *name
                        && !super::returned_member_effect::is_test_library(&import.source)
                })
        });
        let steady = !renders
            || (members.steady_renders
                && !members.outer_names.contains("console")
                && !test
                    .mocks_in_file
                    .iter()
                    .any(|mock| mock.specifier.contains("react")));
        keys.is_disjoint(&members.keys)
            && !reaches_other_code
            && steady
            && !super::returned_member_effect::setup_hook_names(&test_source, &owner_names)
    };
    scopes
        .into_iter()
        .find(|scope| {
            witnesses
                .iter()
                .all(|candidate| unread_by(scope, candidate))
        })
        .or_else(|| ts_unread_ref_write(context, place, change))
}

/// The names `test` may call the owner by; a static method is called as
/// `Class.method`.
fn ts_owner_names(context: &TsPostLadderContext<'_>, test: &TypeScriptTest) -> Vec<String> {
    let owner = context.owner;
    if owner.owner_kind == OwnerKind::ClassMethod {
        let classes = super::related_tests::class_names_for_class_method_owner(
            test,
            owner,
            context.alias_map,
            context.workspace_root,
        );
        return classes
            .iter()
            .map(|class| format!("{class}.{}", owner.name))
            .collect();
    }
    let mut names = vec![owner.name.as_str()];
    names.extend(import_alias_owner_locals(
        test,
        context.owner,
        context.alias_map,
        context.workspace_root,
    ));
    names.extend(default_import_owner_locals(
        test,
        context.owner,
        context.alias_map,
        context.workspace_root,
    ));
    names.into_iter().map(str::to_string).collect()
}

/// #21299: a write to an owner-local Vue ref no test reads after it ran. Every
/// test of every related file counts, whatever it asserts with: a
/// `toBeGreaterThan`, a `vi.waitFor` or a `throw` after the write notices the
/// edit too.
fn ts_unread_ref_write(
    context: &TsPostLadderContext<'_>,
    place: super::returned_member_effect::OwnerPlace<'_>,
    change: super::returned_member_effect::ChangedText<'_>,
) -> Option<super::returned_member_effect::EffectScope> {
    use super::returned_member_effect::{
        EffectScope, is_owner_root, is_test_library, later_read_scope, names_owner_outside_tests,
        owner_root, tested_members,
    };
    let facts = context.ref_write?;
    let root = context.workspace_root?;
    let old_file = |text: &str, at: Option<usize>| {
        Some((facts.old_source.as_deref()?, facts.old_line(text, at)?))
    };
    let found = later_read_scope(place, change, old_file)?;
    let EffectScope::LaterRead { scope, .. } = &found else {
        return None;
    };
    let files: std::collections::BTreeSet<&Path> = context
        .candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .map(|candidate| candidate.test.file.as_path())
        .collect();
    // Reading a value with one of these for the write runs code.
    let conversions = ["valueOf", "toPrimitive", "toString() {"];
    let converts = |source: &str| conversions.iter().any(|name| source.contains(name));
    // A test the owner's own file holds is in no related file.
    if place.source.contains("import.meta.vitest") || converts(place.source) {
        return None;
    }
    let unread_in =
        |file: &Path| {
            let Some(source) =
                super::read_source_text(&root.join(file)).map(super::bounded_read::normalize_crlf)
            else {
                return false;
            };
            let tests: Vec<&TypeScriptTest> = context
                .all_tests
                .iter()
                .filter(|test| test.file == file)
                .collect();
            // Every test of a file holds the file's imports and mocks.
            let Some(first) = tests.first() else {
                return false;
            };
            let names = ts_owner_names(context, first);
            if names.is_empty() {
                return false;
            }
            first.imports_in_file.iter().all(|import| {
                is_test_library(&import.source) || is_owner_root(&names, &import.local)
            }) && !first
                .mocks_in_file
                .iter()
                .any(|mock| mock.specifier.contains("vue"))
                && !super::offpath_mocks::loads_modules_dynamically(&source)
                && super::offpath_mocks::imported_modules(&source)
                    .into_iter()
                    .all(|module| {
                        // `import './more'` names nothing, and may hold more tests.
                        is_test_library(module)
                            || first
                                .imports_in_file
                                .iter()
                                .any(|import| import.source == module)
                    })
                && !converts(&source)
                && !names_owner_outside_tests(file, &source, &names, &tests)
                && tests.iter().all(|test| {
                    let body = ts_mask_literals_and_comments(&test.body_text);
                    !names
                        .iter()
                        .any(|name| ts_references_identifier(&body, owner_root(name)))
                        || tested_members(file, &test.body_text, &names)
                            .and_then(|members| scope.read_by(&members))
                            == Some(false)
                })
        };
    (files.into_iter().all(unread_in) && !(facts.loaded_by_other_tests)()).then_some(found)
}

/// RIPR-SPEC-0246 rule 6: `true` only when the changed line is located in a
/// `catch` arm of the owner and every related test is a direct owner call
/// whose whole file (and imports) show no signal that could throw or reject.
/// Anything unreadable returns `false` and keeps the ladder verdict.
fn ts_catch_arm_unreached(context: &TsPostLadderContext<'_>) -> bool {
    let owner = context.owner;
    let (Some(source), Some(root)) = (owner.source_text.as_deref(), context.workspace_root) else {
        return false;
    };
    if context.candidates.is_empty()
        || !super::catch_arm_guard::changed_line_in_catch_arm(
            source,
            owner.start_line,
            context.line,
            context.line_text,
            &owner.params,
        )
    {
        return false;
    }
    context.candidates.iter().all(|candidate| {
        let test = candidate.test;
        matches!(
            candidate.relation,
            TypeScriptRelationKind::DirectOwnerCall
                | TypeScriptRelationKind::ImportAliasOwnerCall
                | TypeScriptRelationKind::ImportedOwnerCall
        ) && test.mocks_in_file.is_empty()
            && test.imports_in_file.iter().all(|import| {
                is_test_framework_source(&import.source)
                    || import.imported.as_deref() == Some(owner.name.as_str())
                    || import.local == owner.name
            })
            && super::read_source_text(&root.join(&test.file))
                .map(super::bounded_read::normalize_crlf)
                .is_some_and(|text| !super::catch_arm_guard::may_throw_or_reject(&text))
    })
}

/// #17777: the parameter whose `JSON.parse` the changed line's `catch` arm
/// guards, when every owner call of every related test passes a valid JSON
/// string literal at that parameter's position, with no spread at or before
/// it. Any call this reader cannot enumerate keeps the verdict.
fn ts_catch_arm_json_parse_unreached(context: &TsPostLadderContext<'_>) -> Option<String> {
    let owner = context.owner;
    let source = owner.source_text.as_deref()?;
    let param = super::catch_arm_guard::catch_arm_guarding_json_parse(
        source,
        owner.start_line,
        context.line,
        context.line_text,
        &owner.params,
    )?;
    // A local `JSON` binding in the owner's module is not the built-in.
    let masked_source = ts_mask_literals_and_comments(source);
    if word_occurrences(&masked_source, "JSON") != masked_source.matches("JSON.parse(").count() {
        return None;
    }
    let index = owner.params.iter().position(|name| *name == param)?;
    let calls = super::rounding_mode_guard::observed_call_arguments(
        owner,
        context.candidates,
        context.all_tests,
        context.alias_map,
        context.workspace_root,
    )?;
    calls
        .iter()
        .all(|arguments| {
            arguments
                .iter()
                .take(index + 1)
                .all(|argument| !argument.trim_start().starts_with("..."))
                && arguments.get(index).is_some_and(|argument| {
                    super::catch_arm_guard::argument_is_valid_json_literal(argument)
                })
        })
        .then_some(param)
}

/// #11034. A predicate edit could move the branch, so the guard alone
/// cannot exclude a call unless only the message at a unique throw changed.
fn ts_unentered_inline_throw(context: &TsPostLadderContext<'_>) -> Option<TsUnenteredGuard> {
    let error = context.ladder.error_facts;
    if !context.single_line_replacement
        || !error.sole_throw_site
        || !error.message_only
        || error.old_message.is_none()
        || error.new_message.is_none()
    {
        return None;
    }
    let owner = context.owner;
    let condition = super::guard_entry_guard::inline_throw_guard(
        owner.source_text.as_deref()?,
        owner.start_line,
        context.line,
        context.line_text,
        &owner.name,
        &owner.params,
    )?;
    ts_excluded_guard_inputs(context, &[condition], true)
}

/// The guard no related test call enters, and what the tests pass instead.
struct TsUnenteredGuard {
    condition: String,
    observed: String,
    /// Some needed condition is an early exit before the line (#17978).
    past_early_exit: bool,
    /// The line is a JSX ternary arm the renders leave untaken (#18263):
    /// the line itself runs, its changed arm does not.
    jsx_arm: bool,
}

impl TsUnenteredGuard {
    /// The finding line: what keeps the changed line from running.
    fn missing(&self, owner_name: &str) -> String {
        if self.jsx_arm {
            format!(
                "The change to `{owner_name}` sits in the arm rendered only when `{}` holds, and no related test renders it that way: {}. The changed arm never renders under the tests, so no assertion can observe it. Add a test that renders `{owner_name}` with that prop.",
                self.condition, self.observed
            )
        } else if self.past_early_exit {
            format!(
                "The change to `{owner_name}` runs only when `{}` holds, and every related test call takes an early `return` or `throw` before it: {}. The changed line never runs under the tests, so no assertion can observe it. Add a test input that gets past the early exit.",
                self.condition, self.observed
            )
        } else {
            format!(
                "The change to `{owner_name}` sits inside `{}`, and no related test call enters it: {}. The changed line never runs under the tests, so no assertion can observe it. Add a test input that enters the guard.",
                self.condition, self.observed
            )
        }
    }
}

/// #8569: `Some` when the changed line sits under `if` / `else` arms and
/// every owner call of every related test passes literal inputs that
/// provably leave one needed condition unmet. Any unreadable piece (a
/// related test that does not call the owner directly, a shadowed or
/// non-call owner reference, a recursive owner, a rebound or defaulted
/// parameter, a non-literal argument) returns `None`, keeping the verdict.
fn ts_unentered_guard(context: &TsPostLadderContext<'_>) -> Option<TsUnenteredGuard> {
    use super::guard_entry_guard::enclosing_conditions;
    let owner = context.owner;
    let source = owner.source_text.as_deref()?;
    if context.candidates.is_empty() {
        return None;
    }
    // An early exit is read only when the diff is this one line: in a wider
    // hunk the exit's own condition may be what changed, and a call that
    // returns early on the new side could have reached this line on the old.
    // A wholly new owner has no old side (#22434).
    let enclosing = enclosing_conditions(source, owner.start_line, context.line, context.line_text)
        .filter(|conditions| {
            context.single_line_replacement
                || context.owner_is_new
                || !conditions.iter().any(|condition| condition.early_exit)
        });
    let after_nonzero_return = enclosing.is_none();
    let conditions = enclosing.or_else(|| {
        let error = context.ladder.error_facts;
        if !context.single_line_replacement
            || !matches!(context.probe_shape.family, ProbeFamily::ErrorPath)
            || !error.sole_throw_site
            || !error.message_only
            || error.old_message.is_none()
            || error.new_message.is_none()
        {
            return None;
        }
        super::guard_entry_guard::isolated_throw_after_return(
            source,
            owner.start_line,
            context.line,
            context.line_text,
            &owner.name,
            &owner.params,
        )
        .map(|condition| vec![condition])
    })?;
    ts_excluded_guard_inputs(context, &conditions, after_nonzero_return)
}

/// #21649: `Some` when the changed line sits under the first `if` of an arrow
/// method of the object the owner returns, and every call of that method on a
/// value the related test files build from the owner leaves it untaken. The
/// reading of the owner and of each test file is `returned_method_guard`;
/// this glue holds the owner-module and import conditions shared with the
/// #8569 rule. Anything unaccounted for keeps the verdict.
fn ts_unentered_returned_method(context: &TsPostLadderContext<'_>) -> Option<TsUnenteredGuard> {
    use super::returned_method_guard::{method_calls_on_owner_values, returned_method_guard};
    let owner = context.owner;
    let root = context.workspace_root?;
    if !context.single_line_replacement || context.candidates.is_empty() {
        return None;
    }
    let guard = returned_method_guard(
        &owner.file,
        owner.source_text.as_deref()?,
        context.line.checked_sub(owner.source_start_line())?,
        context.line_text,
    )?;
    // Another mention in the owner's module could call the method there.
    if !owner_module_names_owner_once(owner, root) {
        return None;
    }
    if context.candidates.iter().any(|candidate| {
        !matches!(
            candidate.relation,
            TypeScriptRelationKind::DirectOwnerCall
                | TypeScriptRelationKind::ImportAliasOwnerCall
                | TypeScriptRelationKind::ImportedOwnerCall
        )
    }) {
        return None;
    }
    let mut visited: std::collections::HashSet<&Path> = std::collections::HashSet::new();
    // The test files whose every use of the owner was read.
    let mut read: Vec<&Path> = Vec::new();
    let mut observed: Vec<String> = Vec::new();
    // Every test file naming the owner, not only the related tests: each can
    // call the method.
    let related = context.candidates.iter().map(|candidate| candidate.test);
    for test in related.chain(context.all_tests.iter()) {
        if !visited.insert(test.file.as_path()) {
            continue;
        }
        let text = ts_snapshot_text(root, &test.file, u64::MAX)??;
        let owner_imports: Vec<String> = test
            .imports_in_file
            .iter()
            .filter(|import| {
                !import.namespace
                    && (import.imported.as_deref() == Some(owner.name.as_str())
                        || import.local == owner.name
                        || owner.exported_as_default
                            && import.imported.as_deref() == Some("default"))
                    && import_source_matches_owner(
                        import,
                        &test.file,
                        owner,
                        context.alias_map,
                        context.workspace_root,
                    )
            })
            .map(|import| import.local.clone())
            .collect();
        let related_file = context
            .candidates
            .iter()
            .any(|candidate| candidate.test.file == test.file);
        if !related_file && owner_imports.is_empty() && word_occurrences(&text, &owner.name) == 0 {
            continue;
        }
        read.push(&test.file);
        if owner_imports.is_empty()
            || test.imports_in_file.iter().any(|import| {
                !owner_imports.contains(&import.local) && !is_test_framework_source(&import.source)
            })
        {
            return None;
        }
        for arguments in method_calls_on_owner_values(&test.file, &text, &owner_imports, &guard)? {
            if !guard.excluded_by(&arguments, &test.file) {
                return None;
            }
            observed.push(format!("`({})`", arguments.join(", ")));
        }
    }
    // Asked last: it reads the whole workspace.
    if observed.is_empty() || ts_another_module_reaches_owner(context, root, &read)? {
        return None;
    }
    observed.sort();
    observed.dedup();
    Some(TsUnenteredGuard {
        condition: guard.display(),
        observed: format!(
            "observed `{}` calls on `{}` results: {}",
            guard.method,
            owner.name,
            observed.join(", ")
        ),
        past_early_exit: false,
        jsx_arm: false,
    })
}

/// The text of `file` in the analyzed snapshot (HEAD under a committed-history
/// diff) when it fits `limit` and the per-file read limit. `Some(None)` for a file that
/// snapshot does not hold; `None` for one over the limit or unreadable.
fn ts_snapshot_text(root: &Path, file: &Path, limit: u64) -> Option<Option<String>> {
    let limit = limit.min(super::ts_file_read_limit());
    let mut read = super::read_workspace_sources_capped(root, &[file.to_path_buf()], limit, limit);
    (read.limits.is_empty() && read.io_failures.is_empty()).then(|| read.sources.remove(file))
}

/// #21649: whether a module other than the owner's and the test files in
/// `read` could call the owner: it names the owner, writes a specifier of the
/// owner's module (an import, a re-export under any name, a loader call),
/// lists a directory and loads by a computed path, or, for a default-exported
/// owner, takes a default from a non-relative specifier. Any module that
/// writes `import.meta.glob` or `require.context` counts, and so does a
/// workspace that may hold component files. The owner's own module counts when
/// it loads itself (`import("./m")`) or binds or changes a built-in the
/// argument reader trusts. `None` when the scan is incomplete, which includes
/// a workspace over the read limits.
fn ts_another_module_reaches_owner(
    context: &TsPostLadderContext<'_>,
    root: &Path,
    read: &[&Path],
) -> Option<bool> {
    let owner = context.owner;
    // A component's script block can call the owner, and the scan reads none.
    if super::discovery::workspace_may_hold_component_sources(root) {
        return Some(true);
    }
    // No excluded patterns: a file left out of analysis can still call.
    let scan = super::collect_workspace_typescript_files_with_handwritten(
        root,
        context.handwritten_files,
        &[],
    );
    if scan.truncated || scan.skipped_links > 0 || scan.unlisted_entries > 0 {
        return None;
    }
    let owner_module = owner_module_source(owner, root)?;
    if !super::returned_method_guard::keeps_built_ins(&owner.file, &owner_module) {
        return Some(true);
    }
    let stems = ts_module_stems(&owner.file)?;
    let mut budget = super::ts_workspace_read_budget();
    for path in &scan.files {
        let relative = path.strip_prefix(root).unwrap_or(path);
        let Some(text) = ts_snapshot_text(root, relative, budget)? else {
            continue;
        };
        budget = budget.saturating_sub(text.len() as u64);
        // A pattern load names no module, in a read test file too.
        if text.contains("import.meta.glob") || text.contains("require.context") {
            return Some(true);
        }
        if read.contains(&relative) {
            continue;
        }
        let is_owner = relative == owner.file.as_path();
        let reaches_module = |specifier: &String| {
            // The last segment also covers an alias the map does not model.
            let last = specifier.rsplit('/').next().unwrap_or(specifier);
            let last = [".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts"]
                .iter()
                .find_map(|extension| last.strip_suffix(extension))
                .unwrap_or(last);
            stems.iter().any(|stem| stem == last)
                || super::related_tests::import_source_resolution(
                    relative,
                    specifier,
                    owner,
                    context.alias_map,
                    context.workspace_root,
                ) == super::related_tests::ImportSourceResolution::OwnerModule
        };
        if !is_owner && word_occurrences(&text, &owner.name) > 0
            || super::offpath_mocks::import_specifiers(&text)
                .iter()
                .any(reaches_module)
            || super::computed_module_loads::lists_files(&text)
                && super::computed_module_loads::computed_load_line(&text).is_some()
            || !is_owner
                && owner.exported_as_default
                && super::returned_method_guard::may_take_a_bare_default(relative, &text)
        {
            return Some(true);
        }
    }
    Some(false)
}

fn ts_excluded_guard_inputs(
    context: &TsPostLadderContext<'_>,
    conditions: &[super::guard_entry_guard::GuardCondition],
    isolated_throw: bool,
) -> Option<TsUnenteredGuard> {
    use super::guard_entry_guard::{
        CallInputs, call_excludes_arm, parameter_defaults, parameter_shapes,
    };
    if context.candidates.is_empty() {
        return None;
    }
    let owner = context.owner;
    let source = owner.source_text.as_deref()?;
    // A destructured options parameter leaves `owner.params` empty (arity is
    // unknown); read the signature itself for it.
    let (params, defaults, options) = if owner.params.is_empty() {
        let shapes = parameter_shapes(source)?;
        (shapes.names, shapes.defaults, shapes.options)
    } else {
        let defaults = parameter_defaults(source, &owner.params)?;
        (owner.params.clone(), defaults, Vec::new())
    };
    // A recursive or re-exported owner can be re-entered with another input.
    // A comment cannot re-enter it, so comments do not count here.
    if let Some(root) = context.workspace_root
        && !owner_module_names_owner_once_outside_comments(owner, root)
        && !owner_module_names_owner_once_beside_properties(owner, root, &params)
    {
        return None;
    }
    let mut observed: Vec<String> = Vec::new();
    for candidate in context.candidates {
        if !matches!(
            candidate.relation,
            TypeScriptRelationKind::DirectOwnerCall
                | TypeScriptRelationKind::ImportAliasOwnerCall
                | TypeScriptRelationKind::ImportedOwnerCall
        ) {
            return None;
        }
        let test = candidate.test;
        let names =
            ts_owner_call_names(candidate, owner, context.alias_map, context.workspace_root);
        let receivers = unshadowed_owner_namespace_receivers(
            test,
            owner,
            context.alias_map,
            context.workspace_root,
        );
        // The whole registration, not the first arrow block in it: text
        // outside any one callback (arguments to `test.each`, statements
        // before a nested arrow) can call the owner too.
        let callback = test.body_text.as_str();
        let masked_body = ts_mask_keeping_byte_offsets(callback);
        // Calls outside the test bodies (a hook, a file-level binding) and
        // imports that are not the owner or a test framework could enter the
        // arm with inputs this reader never sees.
        let root = context.workspace_root?;
        for import in &test.imports_in_file {
            if context
                .reexport_index
                .is_other_default_spy(test, owner, &import.local)
            {
                // This source can only supply the unrelated spy's receiver.
                continue;
            }
            if import.namespace {
                if !receivers.contains(&import.local) && !is_test_framework_source(&import.source) {
                    return None;
                }
            } else if import.imported.as_deref() == Some(owner.name.as_str())
                || import.local == owner.name
                || (import.imported.as_deref() == Some("default")
                    && names.contains(&import.local.as_str()))
            {
                if !import_source_matches_owner(
                    import,
                    &test.file,
                    owner,
                    context.alias_map,
                    context.workspace_root,
                ) {
                    return None;
                }
            } else if !is_test_framework_source(&import.source) {
                return None;
            }
        }
        let file_names: Vec<&str> = names
            .iter()
            .copied()
            .chain(receivers.iter().map(String::as_str))
            .collect();
        if !test_file_names_owner_only_beside_inert_constants(
            test,
            context.all_tests,
            &file_names,
            root,
        ) && !test_file_names_owner_only_beside_inlined_helpers(
            test,
            context.all_tests,
            &file_names,
            root,
        ) {
            return None;
        }
        // A file-local helper (`check = (c) => price(3, c)`) could enter the
        // arm with an input the test text does not show: only the owner and
        // the test framework's own calls are readable.
        let allowed: Vec<&str> = names
            .iter()
            .copied()
            .chain(["expect", "assert", "test", "it", "describe"])
            .collect();
        let registration = super::guard_entry_guard::registration_root_as_test(callback);
        let mut spy_handles = context
            .reexport_index
            .other_default_spy_handles(test, owner);
        let allowed_receivers = if spy_handles.is_empty() {
            &receivers
        } else {
            spy_handles.extend_from_slice(&receivers);
            &spy_handles
        };
        if !super::guard_entry_guard::calls_only_allowed(&registration, &allowed, allowed_receivers)
        {
            return None;
        }
        // A body binding of `undefined`, `NaN` or `Infinity` makes an
        // argument spelled that way a local value, not the literal the call
        // reader takes it for.
        if ["undefined", "NaN", "Infinity"]
            .iter()
            .any(|literal| local_identifier_declared_in_test_body(&test.body_text, literal))
        {
            return None;
        }
        let row_bodies = super::table_rows::each_row_bodies(callback.trim());
        let mut calls = 0usize;
        for name in names {
            // An object key spelled like the owner (`name({ name: "bo" })`)
            // is not a reference to it.
            let masked_body = super::guard_entry_guard::blank_object_keys(&masked_body, name);
            if local_identifier_declared_in_test_body(&test.body_text, name)
                || !every_owner_reference_is_a_call(&masked_body, name, &receivers)
            {
                return None;
            }
            let owner_calls = owner_call_arguments(callback, name, &receivers);
            if owner_calls.len()
                != super::guard_entry_guard::owner_reference_count(&masked_body, name)
            {
                return None;
            }
            // #17978: an inline literal `test.each` table runs the callback
            // once per row, so each row's literals are the call's inputs.
            let owner_calls = match &row_bodies {
                Some(rows) => {
                    let per_row = owner_calls.len();
                    let mut calls = Vec::new();
                    for row in rows {
                        let row_calls = owner_call_arguments(row, name, &receivers);
                        if row_calls.len() != per_row {
                            return None;
                        }
                        calls.extend(row_calls);
                    }
                    calls
                }
                None => owner_calls,
            };
            for arguments in owner_calls {
                // An actual argument named `undefined` may also bind a local value.
                // Isolated throws require a numeric argument at every position.
                if isolated_throw
                    && (arguments.len() != params.len()
                        || arguments
                            .iter()
                            .any(|arg| signed_numeric_expected_value(arg).is_none()))
                {
                    return None;
                }
                calls += 1;
                // #20152: an argument held in a qualifying test-body `const`
                // (`const empty: number[] = []; sum(empty)`) reads as the
                // literal it binds; anything else keeps the written argument.
                let resolved_arguments: Vec<String> = arguments
                    .iter()
                    .map(|argument| {
                        let trimmed = argument.trim();
                        if is_bare_identifier(trimmed) {
                            ts_const_literal_binding(callback, &masked_body, trimmed)
                                .unwrap_or_else(|| argument.clone())
                        } else {
                            argument.clone()
                        }
                    })
                    .collect();
                let inputs = CallInputs {
                    owner_source: source,
                    params: &params,
                    defaults: &defaults,
                    options: &options,
                    arguments: &resolved_arguments,
                    test_file: &test.file,
                };
                if !call_excludes_arm(&inputs, conditions) {
                    return None;
                }
                observed.push(if arguments.is_empty() {
                    "no arguments".to_string()
                } else {
                    format!("({})", arguments.join(", "))
                });
            }
        }
        if calls == 0 {
            return None;
        }
    }
    observed.sort();
    observed.dedup();
    Some(TsUnenteredGuard {
        past_early_exit: conditions.iter().any(|condition| condition.early_exit),
        jsx_arm: false,
        condition: conditions
            .iter()
            .map(|condition| condition.display())
            .collect::<Vec<_>>()
            .join(" && "),
        observed: format!(
            "observed `{}` calls: {}",
            owner.name,
            observed
                .iter()
                .map(|call| format!("`{call}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    })
}

/// #20152: the literal text a test-body `const` binds `name` to, when the
/// binding is the only thing the body does with the name: one `const`
/// declarator (an optional type annotation is allowed) whose initializer is
/// an array literal or a primitive literal, and exactly one other mention of
/// the name in the whole test body (the owner call). A `let`/`var`, a second
/// declaration, a mutation or any further mention (which is where a mutation
/// would have to appear) fails closed. `masked` is the length-preserving
/// masked form of `callback`, so offsets read in one index the other and
/// mentions inside strings or comments are not counted.
fn ts_const_literal_binding(callback: &str, masked: &str, name: &str) -> Option<String> {
    if !is_bare_identifier(name) || masked.len() != callback.len() {
        return None;
    }
    let boundary = |at: usize| {
        !masked[..at]
            .ends_with(|c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '$')
            && !identifier_continues(&masked[at + name.len()..])
    };
    let mentions: Vec<usize> = masked
        .match_indices(name)
        .map(|(at, _)| at)
        .filter(|at| boundary(*at))
        .collect();
    let [declaration, _call] = mentions.as_slice() else {
        return None;
    };
    let before = masked[..*declaration].trim_end();
    let before_const = before.strip_suffix("const")?;
    if before_const.ends_with(|c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '$')
    {
        return None;
    }
    let rest = callback[*declaration + name.len()..].trim_start();
    let rest = if let Some(annotated) = rest.strip_prefix(':') {
        let (annotation, after) = annotated.split_once('=')?;
        if annotation.trim().is_empty()
            || annotation.contains([';', '(', ')', '{', '}', '\n'])
            || after.starts_with(['=', '>'])
        {
            return None;
        }
        after
    } else {
        let after = rest.strip_prefix('=')?;
        if after.starts_with(['=', '>']) {
            return None;
        }
        after
    };
    // The initializer runs to the statement's `;` at bracket depth zero.
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut end = None;
    for (at, c) in rest.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            ';' if depth == 0 => {
                end = Some(at);
                break;
            }
            _ => {}
        }
    }
    let initializer = rest[..end?].trim();
    let array = initializer.starts_with('[') && initializer.ends_with(']') && {
        let mut depth = 0usize;
        let mut closes_at_end = false;
        for (at, c) in initializer.char_indices() {
            match c {
                '[' => depth += 1,
                ']' => {
                    depth = depth.checked_sub(1)?;
                    closes_at_end = depth == 0 && at == initializer.len() - 1;
                    if depth == 0 && !closes_at_end {
                        break;
                    }
                }
                _ => {}
            }
        }
        closes_at_end
    };
    let quoted = ['"', '\''].iter().any(|quote| {
        initializer
            .strip_prefix(*quote)
            .and_then(|inner| inner.strip_suffix(*quote))
            .is_some_and(|inner| !inner.contains(*quote))
    });
    let primitive = matches!(initializer, "true" | "false" | "null" | "undefined")
        || (initializer.len() >= 2 && !initializer.contains('\n') && quoted)
        || {
            let digits = initializer.strip_prefix('-').unwrap_or(initializer);
            !digits.is_empty()
                && digits.chars().next().is_some_and(|c| c.is_ascii_digit())
                && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
                && digits.matches('.').count() <= 1
        };
    (array || primitive).then(|| initializer.to_string())
}

fn ts_render_unseen_next_step(owner: &TypeScriptOwner) -> String {
    format!(
        "Render `{}` in a test with props for which the old and the new code show something different, and assert what differs.",
        owner.name
    )
}

/// What the related tests see of a component change (RIPR-SPEC-0471).
enum TsRenderReading<'a> {
    /// Rule 1: every test passes on both versions; the missing line.
    Unseen(String),
    /// Rule 2: this assertion holds on one of the two versions only.
    Seen(&'a TypeScriptTest, &'a TypeScriptAssertion),
}

fn ts_render_seen_summary(
    owner: &TypeScriptOwner,
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
) -> String {
    format!(
        "Worked out from source, the assertion of `{}` ({}:{}) holds for only one of the pages that `{}` renders before and after the change.",
        test.name,
        normalized_path(&test.file),
        test.evidence_line(assertion),
        owner.name
    )
}

/// RIPR-SPEC-0471 (#17571): one test whose assertion holds on one version
/// only notices the change. A change that every related test answers the same
/// way is noticed by none; one test that cannot be worked out leaves that
/// open.
fn ts_render_reading<'a>(
    workspace_root: Option<&Path>,
    owner: &TypeScriptOwner,
    (line, old_line_text, line_text): (usize, Option<&str>, &str),
    candidates: &[TypeScriptRelatedCandidate<'a>],
) -> Option<TsRenderReading<'a>> {
    use render_run::TestAnswer;
    let mut tests: Vec<&'a TypeScriptTest> = Vec::new();
    for candidate in candidates {
        if !tests.iter().any(|test| std::ptr::eq(*test, candidate.test)) {
            tests.push(candidate.test);
        }
    }
    let outcomes = render_run::outcomes(
        workspace_root?,
        &owner.file,
        (line, old_line_text?, line_text),
        &tests,
    )?;
    let seen = tests.iter().zip(&outcomes).find_map(|(test, outcome)| {
        let outcome = outcome.as_ref()?;
        let ((TestAnswer::Passes, TestAnswer::FailsAt(first, last))
        | (TestAnswer::FailsAt(first, last), TestAnswer::Passes)) = (outcome.before, outcome.after)
        else {
            return None;
        };
        let mut there = test.assertions.iter().filter(|assertion| {
            (first..=last).contains(&assertion.line) && assertion.observed_expression.is_some()
        });
        // Lines do not tell two checks on one line apart.
        let assertion = there.next().filter(|_| there.next().is_none())?;
        Some(TsRenderReading::Seen(test, assertion))
    });
    if seen.is_some() {
        return seen;
    }
    let unseen = outcomes.iter().all(|outcome| {
        outcome.is_some_and(|outcome| {
            (outcome.before, outcome.after) == (TestAnswer::Passes, TestAnswer::Passes)
        })
    });
    unseen.then(|| {
        let names: Vec<String> = tests
            .iter()
            .take(MAX_LISTED_ENTRY_NAMES)
            .map(|test| format!("`{}`", test.name))
            .collect();
        TsRenderReading::Unseen(format!(
            "No related test notices the change to `{}`: with the props that {} use{}, the old and the new code give every assertion the same answer.",
            owner.name,
            match tests.len().saturating_sub(names.len()) {
                0 => names.join(", "),
                more => format!("{} and {more} more", names.join(", ")),
            },
            if tests.len() == 1 { "s" } else { "" },
        ))
    })
}

/// #18263: `Some` when the changed line edits one arm of a JSX ternary over
/// a destructured prop (`{loading ? 'wait' : 'go'}`) and every related test
/// renders the owner only as JSX elements whose literal attributes leave
/// that arm untaken (`<Btn />` makes `loading` `undefined`). Read like the
/// #8569 `if`-arm rule with the element as the call. Each related test must
/// relate by a direct, aliased or re-export-chain import of the owner, load
/// nothing but the owner, the test runner and `@testing-library/*`, and name
/// the owner nowhere outside its test bodies; anything else keeps the verdict.
fn ts_unrendered_jsx_arm(context: &TsPostLadderContext<'_>) -> Option<TsUnenteredGuard> {
    use super::guard_entry_guard::jsx_prop_arm::{
        changed_prop_arm, jsx_source_type, renders_leaving_arm_untaken,
    };
    let owner = context.owner;
    if !context.single_line_replacement || context.candidates.is_empty() {
        return None;
    }
    let arm = changed_prop_arm(
        owner.source_text.as_deref()?,
        context.line_text,
        context.old_line_text?,
        jsx_source_type(&owner.file)?,
    )?;
    let root = context.workspace_root?;
    // A second mention of the owner in its module (a recursive render, a
    // `defaultProps` assignment, a re-export) can feed it other props.
    if !owner_module_names_owner_once(owner, root) {
        return None;
    }
    let mut observed: Vec<String> = Vec::new();
    for candidate in context.candidates {
        let chain = candidate.relation == TypeScriptRelationKind::ReExportChainFollowed;
        if !chain
            && !matches!(
                candidate.relation,
                TypeScriptRelationKind::DirectOwnerCall
                    | TypeScriptRelationKind::ImportAliasOwnerCall
                    | TypeScriptRelationKind::ImportedOwnerCall
            )
        {
            return None;
        }
        let test = candidate.test;
        let source_type = jsx_source_type(&test.file)?;
        // Every local an owner import binds, so a second binding
        // (`import { Btn, Btn as LoadingBtn }`) cannot render unread
        // (Devin on #18310).
        let mut owner_locals: Vec<&str> = Vec::new();
        for import in &test.imports_in_file {
            let names_owner = import.imported.as_deref() == Some(owner.name.as_str())
                || import.local == owner.name;
            if names_owner && !import.namespace {
                owner_locals.push(import.local.as_str());
            }
            let readable = if import.namespace {
                is_test_framework_source(&import.source)
            } else if names_owner {
                // The re-export-chain relation already resolved the barrel
                // import of the owner's own name.
                (chain && import.imported.as_deref() == Some(owner.name.as_str()))
                    || import_source_matches_owner(
                        import,
                        &test.file,
                        owner,
                        context.alias_map,
                        context.workspace_root,
                    )
            } else {
                is_test_framework_source(&import.source)
                    || import.source.starts_with("@testing-library/")
            };
            if !readable {
                return None;
            }
        }
        let names =
            ts_owner_call_names(candidate, owner, context.alias_map, context.workspace_root);
        if owner_locals
            .iter()
            .any(|local| !names.iter().any(|name| name == local))
        {
            return None;
        }
        if !test_file_names_owner_only_beside_inert_constants(test, context.all_tests, &names, root)
        {
            return None;
        }
        // An escaped identifier (`undef\u0069ned`) binds a name the
        // byte-matching checks below cannot see (CodeRabbit on #18310).
        if test.body_text.contains("\\u") {
            return None;
        }
        if names
            .iter()
            .chain([&"undefined"])
            .any(|name| local_identifier_declared_in_test_body(&test.body_text, name))
            // An imported `undefined` makes an explicit `undefined` attribute
            // something else (CodeRabbit on #18310).
            || test
                .imports_in_file
                .iter()
                .any(|import| import.local == "undefined")
        {
            return None;
        }
        // Testing Library's `render`, by its local names; an element is read
        // only as the whole argument of one of them (CodeRabbit on #18310).
        let render_names: Vec<&str> = test
            .imports_in_file
            .iter()
            .filter(|import| {
                !import.namespace
                    && import.source.starts_with("@testing-library/")
                    && import.imported.as_deref() == Some("render")
            })
            .map(|import| import.local.as_str())
            .collect();
        if render_names
            .iter()
            .any(|name| local_identifier_declared_in_test_body(&test.body_text, name))
        {
            return None;
        }
        let renders =
            renders_leaving_arm_untaken(&test.body_text, &names, &render_names, &arm, source_type)?;
        if renders.is_empty() {
            return None;
        }
        observed.extend(renders);
    }
    observed.sort();
    observed.dedup();
    Some(TsUnenteredGuard {
        condition: arm.display(),
        observed: format!(
            "observed `{}` renders: {}",
            owner.name,
            observed
                .iter()
                .map(|render| format!("`{render}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        // An untaken ternary arm is a branch, never an early exit (#17978).
        past_early_exit: false,
        jsx_arm: true,
    })
}

/// The finding line for a default no related call lets apply.
fn ts_unused_default_missing(owner_name: &str, unused: &TsUnusedDefault) -> String {
    use super::unused_default_guard::DefaultEdit;
    let (verb, article, advice) = match unused.edit {
        DefaultEdit::Moved => ("moves", "the", "Add a call that omits the argument."),
        DefaultEdit::Added => ("adds", "a", "Add a call that omits the argument."),
        DefaultEdit::Removed => (
            "removes",
            "the",
            "If a caller may still omit the argument, add a call that does.",
        ),
    };
    format!(
        "The change to `{owner_name}` only {verb} {article} default value of `{}`, and every related call passes that argument: {}. The default never applies under the tests, so no assertion can observe it. {advice}",
        unused.parameter, unused.observed
    )
}

/// The default parameter no related call lets apply, and the calls seen.
struct TsUnusedDefault {
    parameter: String,
    edit: super::unused_default_guard::DefaultEdit,
    observed: String,
}

/// #15393: `Some` when the edit changes, adds (#21843) or removes only one
/// default parameter value of the owner, and every call that can reach the
/// owner passes a value at that position that cannot be `undefined`, so the
/// default never applies. Calls
/// are read from the direct related tests and from the owner's own module;
/// any other workspace file that names the owner, a non-direct relation, a
/// shadowed or non-call owner reference, a spread, an identifier argument or
/// an incomplete workspace scan returns `None`, keeping the verdict.
/// The arguments of the call at every code reference to `name`: each word
/// occurrence in `masked` (comments and literals blanked) must open a call
/// whose arguments parse in `text`. `None` when any reference does not, so a
/// call the argument reader drops (`name /* c */ ()`, an argument it cannot
/// balance) refuses instead of leaving only the parsed calls to witness the
/// default (#15393 review). The mask blanks each character to one space, so
/// a reference is aligned by character position, not byte offset: a
/// non-ASCII comment or string keeps the two texts comparable.
fn ts_calls_at_code_references(text: &str, masked: &str, name: &str) -> Option<Vec<Vec<String>>> {
    if name.is_empty() {
        return None;
    }
    let text_offsets: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    let masked_offsets: Vec<usize> = masked.char_indices().map(|(at, _)| at).collect();
    if text_offsets.len() != masked_offsets.len() {
        return None;
    }
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$';
    let mut calls = Vec::new();
    for (idx, _) in masked.match_indices(name) {
        let before = masked[..idx].chars().next_back();
        let after = masked[idx + name.len()..].chars().next();
        if before.is_some_and(is_ident) || after.is_some_and(is_ident) {
            continue;
        }
        let position = masked_offsets.binary_search(&idx).ok()?;
        let rest = text
            .get(*text_offsets.get(position)?..)?
            .strip_prefix(name)?;
        let inner = rest.trim_start().strip_prefix('(')?;
        calls.push(positional_prefix(balanced_call_arguments(inner)?));
    }
    Some(calls)
}

/// Method names the language or a host calls implicitly, with arguments
/// no text scan of the workspace sees (#16970 review).
const TS_IMPLICITLY_CALLED_METHODS: &[&str] = &[
    "toString",
    "valueOf",
    "toJSON",
    "then",
    "toLocaleString",
    "handleEvent",
    "next",
    "return",
    "throw",
    // Stream sources, sinks and transformers: a host calls these on an
    // object passed to `new ReadableStream(c)` and the like.
    "start",
    "pull",
    "cancel",
    "write",
    "close",
    "abort",
    "transform",
    "flush",
];

/// `true` when `text` holds a string literal that is exactly `name`
/// (`m['pick']()`, `this[ "inc" ]()`, `const { 'inc': f } = c`,
/// `const k = 'inc'; c[k]()`): the owner can be reached under a key the
/// masked text scan cannot see (#16970 review). A test or suite title
/// (`describe('pick', ...)`, `it.only('pick', ...)`) names no key.
fn ts_names_by_quoted_key(text: &str, name: &str) -> bool {
    const REGISTRARS: &[&str] = &["describe", "it", "test", "suite", "bench", "context"];
    let is_title = |prefix: &str, rest: &str| {
        let Some(callee) = prefix.trim_end().strip_suffix('(') else {
            return false;
        };
        let callee = callee.trim_end();
        let start = callee
            .char_indices()
            .rev()
            .find(|(_, ch)| {
                !(crate::analysis::is_name_letter(ch) || *ch == '_' || *ch == '$' || *ch == '.')
            })
            .map_or(0, |(at, ch)| at + ch.len_utf8());
        let head = callee[start..].split('.').next().unwrap_or_default();
        REGISTRARS.contains(&head) && rest.trim_start().starts_with(',')
    };
    ['\'', '"', '`'].iter().any(|quote| {
        let literal = format!("{quote}{name}{quote}");
        text.match_indices(&literal)
            .any(|(at, _)| !is_title(&text[..at], &text[at + literal.len()..]))
    })
}

/// The byte offset just past `new ClassName(...)` when `text` starts with
/// that construction (whitespace after `new` required, so a `newCounter()`
/// factory does not match), or `None`.
fn ts_construction_end(text: &str, class_name: &str) -> Option<usize> {
    let rest = text.strip_prefix("new")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim_start().strip_prefix(class_name)?;
    if rest.chars().next().is_some_and(|ch| {
        crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$' || ch == '.'
    }) {
        return None;
    }
    let arguments = rest.trim_start().strip_prefix('(')?;
    let mut depth = 0usize;
    for (at, ch) in arguments.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' if depth == 0 => {
                return Some(text.len() - arguments.len() + at + 1);
            }
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The start of the trailing identifier of `text` (char-boundary safe).
fn ts_trailing_identifier_start(text: &str) -> usize {
    text.char_indices()
        .rev()
        .find(|(_, ch)| !(crate::analysis::is_name_letter(ch) || *ch == '_' || *ch == '$'))
        .map_or(0, |(at, ch)| at + ch.len_utf8())
}

/// `true` when every member call of method `name` in masked test `body` is
/// made on the owner's class (`Counter.inc(1)`), on a fresh instance
/// (`new Counter().inc(1)`), or on a local declared as `new Counter(...)`
/// whose every other mention is a member access or `expect(c)`. Any other
/// receiver (`[new Cursor()].at(0)` calls `Array.at`; a reassigned,
/// destructured or shadowing `c`) may be another type's method, so its
/// filled call is no witness for the owner (#16970 review).
fn ts_method_receivers_are_owner_instances(
    body: &str,
    name: &str,
    class_name: Option<&str>,
) -> bool {
    let Some(class_name) = class_name.filter(|class| !class.is_empty()) else {
        return false;
    };
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$';
    // The class name must mean the owner's class everywhere in the body:
    // each mention constructs it (`new Counter(`), reads a static member
    // (`Counter.x`) or annotates a typed declaration (`c: Counter =`). Any
    // other mention (`const Counter = other`, `Counter => ...`,
    // `{ Other: Counter }`) may shadow it.
    let class_unshadowed = body.match_indices(class_name).all(|(at, _)| {
        let before = &body[..at];
        let after = &body[at + class_name.len()..];
        if before.chars().next_back().is_some_and(is_ident)
            || after.chars().next().is_some_and(is_ident)
        {
            return true;
        }
        let lead = before.trim_end();
        let trail = after.trim_start();
        let constructed = lead
            .strip_suffix("new")
            .is_some_and(|head| !head.chars().next_back().is_some_and(is_ident))
            && before.ends_with(char::is_whitespace);
        let member = (trail.starts_with('.') && !trail.starts_with("..")
            || trail.starts_with("?."))
            && !lead.ends_with('.');
        let annotation = lead.ends_with(':')
            && trail
                .strip_prefix('=')
                .is_some_and(|value| !value.starts_with('=') && !value.starts_with('>'));
        constructed || member || annotation
    });
    if !class_unshadowed {
        return false;
    }
    // Whether `ident` is declared once as `new ClassName(...)` and every
    // other mention only reads a member or is passed to `expect`.
    let bound_to_owner = |ident: &str| {
        let mut declarations = 0usize;
        for (at, _) in body.match_indices(ident) {
            let before = &body[..at];
            let after = &body[at + ident.len()..];
            if before.chars().next_back().is_some_and(is_ident)
                || after.chars().next().is_some_and(is_ident)
            {
                continue;
            }
            let lead = before.trim_end();
            let trail = after.trim_start();
            if lead.ends_with('.') && !lead.ends_with("..") {
                // `x.c` names another object's member, not this local.
                continue;
            }
            if trail.starts_with('.') && !trail.starts_with("..")
                || trail.starts_with("?.")
                || trail.starts_with("!.")
            {
                continue;
            }
            if trail.starts_with(')') && lead.ends_with("expect(") {
                continue;
            }
            let declared = ["const", "let", "var"].iter().any(|keyword| {
                lead.strip_suffix(keyword)
                    .is_some_and(|head| !head.chars().next_back().is_some_and(is_ident))
            });
            if !declared {
                return false;
            }
            let mut value = trail;
            if let Some(typed) = value.strip_prefix(':') {
                let Some(rest) = typed.trim_start().strip_prefix(class_name) else {
                    return false;
                };
                value = rest.trim_start();
            }
            let Some(value) = value.strip_prefix('=') else {
                return false;
            };
            let value = value.trim_start();
            let Some(end) = ts_construction_end(value, class_name) else {
                return false;
            };
            // The statement must end at the construction: `;`, a block end,
            // or a new line that starts a new statement (not `.clone()`).
            let raw_tail = &value[end..];
            let tail = raw_tail.trim_start();
            let line_break = raw_tail[..raw_tail.len() - tail.len()].contains('\n');
            let ends = tail.is_empty()
                || tail.starts_with(';')
                || tail.starts_with('}')
                || line_break
                    && tail.chars().next().is_some_and(is_ident)
                    && !["as", "satisfies", "instanceof", "in"].iter().any(|word| {
                        tail.strip_prefix(word)
                            .is_some_and(|rest| !rest.chars().next().is_some_and(is_ident))
                    });
            if !ends {
                return false;
            }
            declarations += 1;
        }
        declarations == 1
    };
    body.match_indices(name).all(|(idx, _)| {
        let before = &body[..idx];
        if before.chars().next_back().is_some_and(is_ident)
            || body[idx + name.len()..]
                .chars()
                .next()
                .is_some_and(is_ident)
        {
            return true;
        }
        let trimmed = before.trim_end();
        let Some(receiver) = trimmed
            .strip_suffix("?.")
            .or_else(|| trimmed.strip_suffix('.'))
        else {
            return false;
        };
        let receiver = receiver.trim_end();
        if receiver.ends_with(')') {
            // `new Counter(...)` ending exactly at the member access, with
            // nothing but an opening delimiter before it.
            return receiver.match_indices("new").any(|(at, _)| {
                let lead = receiver[..at].trim_end();
                ts_construction_end(&receiver[at..], class_name) == Some(receiver.len() - at)
                    && (lead.is_empty() || lead.ends_with(['(', ',', '[', '{', ';', '=']))
                    && !lead.ends_with("?.(")
            });
        }
        let start = ts_trailing_identifier_start(receiver);
        let ident = &receiver[start..];
        if ident.is_empty() || receiver[..start].trim_end().ends_with('.') {
            return false;
        }
        ident == class_name || bound_to_owner(ident)
    })
}

/// `true` when the declaration of class `class_name` in `source` has an
/// `extends` clause, or the class cannot be found: a base class (often a
/// library's) may call the method where no workspace file names it.
fn ts_owner_class_extends(source: &str, class_name: Option<&str>) -> bool {
    let Some(class_name) = class_name.filter(|name| !name.is_empty()) else {
        return true;
    };
    let masked = ts_mask_literals_and_comments(source);
    let needle = format!("class {class_name}");
    let mut found = false;
    for (idx, _) in masked.match_indices(&needle) {
        let after = &masked[idx + needle.len()..];
        if after
            .chars()
            .next()
            .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
        {
            continue;
        }
        found = true;
        // The heading ends at the first `{` outside type parameters, so a
        // generic default (`class C<T = {}> extends B {`) is read through.
        let mut depth = 0usize;
        let mut previous = ' ';
        let mut end = after.len();
        for (at, ch) in after.char_indices() {
            match ch {
                '<' => depth += 1,
                '>' if previous != '=' => depth = depth.saturating_sub(1),
                '{' if depth == 0 => {
                    end = at;
                    break;
                }
                _ => {}
            }
            previous = ch;
        }
        let heading = &after[..end];
        if word_occurrences(heading, "extends") > 0 {
            return true;
        }
    }
    !found
}

/// #16970: an ordinary class method is called on a receiver (`c.inc(1)`,
/// `this.inc()`), not by its bare name.
fn ts_default_method_owner(owner: &TypeScriptOwner) -> bool {
    matches!(owner.owner_kind, OwnerKind::Method | OwnerKind::ClassMethod)
        && owner.method_kind == TypeScriptMethodKind::Ordinary
}

/// The calls every related candidate makes to the owner, with the changed
/// default parameter they are read against and the test files they come
/// from. `None` on any relation, shadowing, computed reference or call the
/// argument reader cannot place, so both default rules fail closed alike.
/// Whether `body` subscripts anything with the string `name`, allowing
/// whitespace inside the brackets: `m [ 'f' ](2, 3)` calls the owner through
/// a namespace the identifier scan cannot see once strings are masked.
fn ts_bracket_string_mentions(body: &str, name: &str) -> bool {
    ['\'', '"', '`'].iter().any(|quote| {
        let needle = format!("{quote}{name}{quote}");
        body.match_indices(&needle)
            .any(|(idx, _)| body[..idx].trim_end().ends_with('['))
    })
}

/// Whether `name` occurs in `masked` as a whole identifier.
fn ts_mentions_identifier(masked: &str, name: &str) -> bool {
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$';
    !name.is_empty()
        && masked.match_indices(name).any(|(idx, _)| {
            !masked[..idx].chars().next_back().is_some_and(is_ident)
                && !masked[idx + name.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_ident)
        })
}

/// The other names the owner's own module binds to the owner: each
/// `owner as alias` specifier of an `export { ... }` clause (grouped or
/// split, on one line or several), `alias = owner` with nothing after the
/// owner name, and `default` for `export default owner`. `None` when the
/// module's code (outside literals and comments) holds a unicode escape,
/// which could spell the owner's name where this text scan cannot see it.
fn ts_owner_module_aliases(text: &str, owner: &str) -> Option<Vec<String>> {
    let masked = ts_mask_literals_and_comments(text);
    // Literal and comment text is masked, so an escape inside a string
    // does not count; an escape in code could spell any identifier.
    if masked.contains("\\u") {
        return None;
    }
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$';
    let mut aliases = Vec::new();
    let mut rest = masked.as_str();
    while let Some(at) = rest.find("export") {
        let after = &rest[at + "export".len()..];
        let boundary = !rest[..at].chars().next_back().is_some_and(is_ident)
            && !after.chars().next().is_some_and(is_ident);
        let clause = after.trim_start();
        if boundary && let Some(inner) = clause.strip_prefix('{') {
            let inner = inner.split('}').next().unwrap_or_default();
            for specifier in inner.split(',') {
                let mut words = specifier.split_whitespace();
                if let (Some(local), Some("as"), Some(alias), None) =
                    (words.next(), words.next(), words.next(), words.next())
                    && local == owner
                {
                    aliases.push(alias.to_string());
                }
            }
        } else if boundary
            && let Some(value) = clause.strip_prefix("default")
            && value
                .trim_start()
                .strip_prefix(owner)
                .is_some_and(|tail| !tail.chars().next().is_some_and(is_ident))
        {
            aliases.push("default".to_string());
        }
        rest = after;
    }
    // `const h = f;`, `h = f`, or `export const h = f`: the owner name is
    // the whole right-hand side.
    for (index, _) in masked.match_indices('=') {
        let before = masked[..index].trim_end();
        let after = &masked[index + 1..];
        if before.ends_with([
            '=', '!', '<', '>', '+', '-', '*', '/', '%', '&', '|', '^', '?',
        ]) || after.starts_with(['=', '>'])
        {
            continue;
        }
        let value = after.trim_start();
        let Some(tail) = value.strip_prefix(owner) else {
            continue;
        };
        let tail = tail.trim_start();
        if !(tail.is_empty() || tail.starts_with([';', ',', ')', '}'])) {
            continue;
        }
        let name: String = before
            .chars()
            .rev()
            .take_while(|ch| is_ident(*ch))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        if !name.is_empty() {
            aliases.push(name);
        }
    }
    Some(aliases)
}

/// Whether every whole-identifier mention of the namespace `receiver` in
/// `masked` reads exactly `receiver.member` (or `receiver?.member`). Any
/// other member (`lib.default`), subscript, destructuring or bare use
/// reaches the module in a way the call reader does not follow.
fn ts_namespace_only_reads_member(masked: &str, receiver: &str, member: &str) -> bool {
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$';
    !receiver.is_empty()
        && masked.match_indices(receiver).all(|(idx, _)| {
            if masked[..idx].chars().next_back().is_some_and(is_ident) {
                return true;
            }
            let after = &masked[idx + receiver.len()..];
            if after.chars().next().is_some_and(is_ident) {
                return true;
            }
            let after = after.trim_start();
            let Some(rest) = after.strip_prefix("?.").or_else(|| after.strip_prefix('.')) else {
                return false;
            };
            let rest = rest.trim_start();
            rest.strip_prefix(member)
                .is_some_and(|tail| !tail.chars().next().is_some_and(is_ident))
        })
}

struct TsDefaultCalls<'a> {
    change: super::unused_default_guard::ChangedDefault,
    /// Argument lists of every related call, as written.
    calls: Vec<Vec<String>>,
    test_files: Vec<&'a Path>,
}

fn ts_related_default_calls<'a>(
    context: &'a TsPostLadderContext<'_>,
    methods: bool,
) -> Option<TsDefaultCalls<'a>> {
    use super::unused_default_guard::changed_default_parameter;
    let owner = context.owner;
    let source = owner.source_text.as_deref()?;
    if context.candidates.is_empty() || owner.name.is_empty() {
        return None;
    }
    let changed = context.line.checked_sub(owner.start_line)?;
    let change = changed_default_parameter(
        &owner.file,
        source,
        changed,
        context.line_text,
        context.old_line_text?,
    )?;
    // #16970: with `methods`, an ordinary class method's member calls on
    // any receiver (`c.inc(1)`, `this.inc()`) are read; each must still
    // pass the position, and a bare reference that is not a call
    // (`arr.map(c.inc)`) refuses. Without it (#14817 `default_applied`)
    // a method owner keeps the function-only relations.
    let method_owner = methods && ts_default_method_owner(owner);
    // A method the runtime calls with no argument the text scan sees
    // (`${c}` calls `toString()`) keeps the verdict (#16970 review).
    if method_owner && TS_IMPLICITLY_CALLED_METHODS.contains(&owner.name.as_str()) {
        return None;
    }
    let references_are_calls = |masked: &str, name: &str, receivers: &[String]| {
        if method_owner {
            every_reference_is_a_call_on_any_receiver(masked, name)
        } else {
            every_owner_reference_is_a_call(masked, name, receivers)
        }
    };
    let mut all_calls: Vec<Vec<String>> = Vec::new();
    let mut test_files: Vec<&Path> = Vec::new();
    for candidate in context.candidates {
        // A method's own relations: an instance or static receiver call.
        let method_relation = method_owner
            && matches!(
                candidate.relation,
                TypeScriptRelationKind::ReceiverOwnerCall | TypeScriptRelationKind::ClassMethodCall
            );
        if !method_relation
            && !matches!(
                candidate.relation,
                TypeScriptRelationKind::DirectOwnerCall
                    | TypeScriptRelationKind::ImportAliasOwnerCall
                    | TypeScriptRelationKind::ImportedOwnerCall
                    // The owner's own name through a barrel; a renaming
                    // re-export refuses in the workspace scan below.
                    | TypeScriptRelationKind::ReExportChainFollowed
            )
        {
            return None;
        }
        let test = candidate.test;
        // Every local the test binds to the owner, whatever relation was
        // selected: `import { f, f as g }` with `f(2); g(2, 3);` is a mixed
        // test, and reading only `f` would credit it (#14817 review).
        let mut names: Vec<&str> = vec![owner.name.as_str()];
        names.extend(import_alias_owner_locals(
            test,
            owner,
            context.alias_map,
            context.workspace_root,
        ));
        names.extend(default_import_owner_locals(
            test,
            owner,
            context.alias_map,
            context.workspace_root,
        ));
        names.sort_unstable();
        names.dedup();
        let receivers = unshadowed_owner_namespace_receivers(
            test,
            owner,
            context.alias_map,
            context.workspace_root,
        );
        let body = test.body_text.as_str();
        // Any string literal spelling the owner's name (`m['f']`,
        // `const k = 'f'; m[k]()`) may be a computed call (#16970, #17019).
        if ts_names_by_quoted_key(body, &owner.name)
            || ts_bracket_string_mentions(body, &owner.name)
        {
            return None;
        }
        let masked_body = ts_mask_literals_and_comments(body);
        // A namespace import of the owner's module reaches the owner only
        // as `lib.f`; `lib.default(2, 3)` for a default-exported owner, a
        // subscript or a destructuring is a call the reader does not see,
        // so any other use of the namespace refuses (#14817 review).
        if owner_namespace_receivers(test, owner, context.alias_map, context.workspace_root)
            .iter()
            .any(|receiver| !ts_namespace_only_reads_member(&masked_body, receiver, &owner.name))
        {
            return None;
        }
        // The binding intake above only keeps an import whose local is
        // written `name(` with no space, so `g (2, 3)` under
        // `import { f as g }` would drop out and its filled call go unread.
        // Any other import of the owner's name (or of `default` for a
        // default-exported owner) that the body mentions refuses instead.
        // A binding from another workspace module can reach the owner too
        // (`export { f as g } from './lib'`, `export const g = f`), and its
        // calls are not read here, so mentioning one refuses as well.
        if test.imports_in_file.iter().any(|import| {
            let binds_owner = import.imported.as_deref() == Some(owner.name.as_str())
                || (owner.exported_as_default && import.imported.as_deref() == Some("default"));
            let other_module = import_names_other_workspace_module(
                import,
                &test.file,
                owner,
                context.alias_map,
                context.workspace_root,
            );
            (binds_owner || other_module)
                && !names.contains(&import.local.as_str())
                && ts_mentions_identifier(&masked_body, &import.local)
        }) {
            return None;
        }
        // The owner's own module can export it again under another name
        // (`export { f as multiply }`, `export const h = f`, a separate
        // `export default f`). An import of such a name resolves to the
        // owner's module but is not read as a call name, so mentioning one
        // refuses (#17004 review). A loader in the body (`require(...)`,
        // `import(...)`) reaches modules this reader does not follow.
        // A unicode escape in code (`\u006dultiply(2, 3)`) can spell any
        // imported name where these identifier scans cannot see it; an
        // escape inside a string or template text is masked and ignored.
        if masked_body.contains("require(")
            || masked_body.contains("import(")
            || masked_body.contains("\\u")
        {
            return None;
        }
        let mut owner_aliases: Option<Option<Vec<String>>> = None;
        for import in &test.imports_in_file {
            let Some(imported) = import.imported.as_deref() else {
                continue;
            };
            if imported == owner.name
                || names.contains(&import.local.as_str())
                || !ts_mentions_identifier(&masked_body, &import.local)
                || !import_source_matches_owner(
                    import,
                    &test.file,
                    owner,
                    context.alias_map,
                    context.workspace_root,
                )
            {
                continue;
            }
            let aliases = owner_aliases.get_or_insert_with(|| {
                let text = super::bounded_read::normalize_crlf(super::read_source_text(
                    &context.workspace_root?.join(&owner.file),
                )?);
                ts_owner_module_aliases(&text, &owner.name)
            });
            // An unreadable owner module or one this scan cannot read
            // (a unicode escape) could bind any name to the owner.
            match aliases {
                Some(aliases) if !aliases.iter().any(|alias| alias == imported) => {}
                _ => return None,
            }
        }
        let mut calls = 0usize;
        for name in names {
            if local_identifier_declared_in_test_body(body, name)
                || !references_are_calls(&masked_body, name, &receivers)
                || (method_owner
                    && !ts_method_receivers_are_owner_instances(
                        &masked_body,
                        name,
                        owner.class_name.as_deref(),
                    ))
            {
                return None;
            }
            for arguments in ts_calls_at_code_references(body, &masked_body, name)? {
                // The text call reader can take a division `/` for a regex
                // opener that swallows later commas (`f(i! / 2, 3, j! / 4)`),
                // shifting which argument sits at the changed position. Both
                // default rules read positions, so any `/` refuses here.
                // A template literal can nest another template inside
                // `${...}`, which the reader's flat quote tracking cannot
                // pair, so a backtick refuses too.
                if arguments
                    .iter()
                    .any(|argument| argument.contains('/') || argument.contains('`'))
                {
                    return None;
                }
                calls += 1;
                all_calls.push(arguments);
            }
        }
        if calls == 0 {
            return None;
        }
        test_files.push(test.file.as_path());
    }
    Some(TsDefaultCalls {
        change,
        calls: all_calls,
        test_files,
    })
}

/// #14817: whether the edit changes only one default parameter value of
/// the owner and every related call omits that argument with no spread, so
/// the new default applies on each call read here. Only the related
/// candidates are read: an omitting call is itself the witness. A call that
/// passes the position (even `undefined`, which this reader does not
/// interpret), spreads an argument, or any shape the call reader cannot
/// place keeps the `infection_unknown` verdict. A call whose argument text
/// holds a `/` is refused by `ts_related_default_calls`, since an undercount
/// would read a passed argument as omitted.
fn ts_default_applied(context: &TsPostLadderContext<'_>) -> bool {
    let Some(found) = ts_related_default_calls(context, false) else {
        return false;
    };
    // Every supplied argument must evaluate without throwing or running
    // code: `f(boom())` never enters `f`, so its omitted default never
    // applies (#17004 review).
    // Binding the earlier parameters must not throw either: a destructured
    // earlier parameter or a throwing earlier default stops the call before
    // the changed default is read.
    // A default on one side only is not read here (#21892).
    found.change.edit == super::unused_default_guard::DefaultEdit::Moved
        && found.change.earlier_bindings_complete
        && found.calls.iter().all(|arguments| {
            arguments.len() <= found.change.index
                && arguments.iter().all(|argument| {
                    !argument.contains("...")
                        && super::unused_default_guard::argument_evaluation_completes(argument)
                })
        })
}

fn ts_unused_default(context: &TsPostLadderContext<'_>) -> Option<TsUnusedDefault> {
    use super::unused_default_guard::argument_is_definitely_defined;
    let owner = context.owner;
    let root = context.workspace_root?;
    let TsDefaultCalls {
        change,
        calls: related_calls,
        test_files,
    } = ts_related_default_calls(context, true)?;
    let method_owner = ts_default_method_owner(owner);
    let references_are_calls = |masked: &str, name: &str, receivers: &[String]| {
        if method_owner {
            every_reference_is_a_call_on_any_receiver(masked, name)
        } else {
            every_owner_reference_is_a_call(masked, name, receivers)
        }
    };
    let fills = |arguments: &[String]| {
        // The text argument reader splits type arguments at their comma
        // (`new Map<string, number>()` reads as two arguments), shifting
        // which argument sits at the changed position, so any `<` or `>`
        // refuses (#16970 review).
        arguments
            .iter()
            .all(|argument| !argument.contains('<') && !argument.contains('>'))
            && arguments
                .iter()
                .take(change.index + 1)
                .all(|argument| !argument.trim_start().starts_with("..."))
            && arguments
                .get(change.index)
                .is_some_and(|argument| argument_is_definitely_defined(argument))
    };
    let mut observed: Vec<String> = Vec::new();
    for arguments in &related_calls {
        if !fills(arguments) {
            return None;
        }
        observed.push(format!("({})", arguments.join(", ")));
    }
    // Any other caller could omit the argument. The owner's own module may
    // call it only with the position filled; any other source or test file
    // that names the owner (outside a pure `export { .. } from` re-export)
    // could be a caller this reader does not resolve.
    let scan = super::collect_workspace_typescript_files_with_handwritten(root, &[], &[]);
    // A truncated scan or a skipped symlink may hide a caller.
    if scan.truncated || scan.skipped_links > 0 {
        return None;
    }
    // A whole-line re-export: nothing but the specifier follows `from`, so
    // blanking or skipping the line drops no code (#15581 review).
    let is_reexport = |line: &str| {
        let line = line.trim_start();
        (line.starts_with("export {") && line.contains("} from ") || line.starts_with("export *"))
            && ts_statement_ends_at_specifier(&ts_mask_literals_and_comments(line), "from")
    };
    let mut texts: Vec<(&Path, String)> = Vec::with_capacity(scan.files.len());
    for path in &scan.files {
        let relative = path.strip_prefix(root).unwrap_or(path);
        // Scanned paths are root-relative: read them under the root, not the
        // process's working directory.
        let text = super::read_source_text(&root.join(relative))?;
        texts.push((relative, super::bounded_read::normalize_crlf(text)));
    }
    // The owner-module checks below (declaration, default export, computed
    // key, base class) run only on the scanned owner file: an owner the scan
    // skipped (an excluded directory) refuses (#16970 review).
    if !texts
        .iter()
        .any(|(relative, _)| *relative == owner.file.as_path())
    {
        return None;
    }
    // The names a loader can use for the owner's module, or for a barrel
    // that re-exports it (`require('./index')` then a computed call): each
    // such file's stem, and its directory for an `index` file.
    let mut owner_stems = ts_module_stems(&owner.file)?;
    for (relative, text) in &texts {
        let barrel = text.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with("export *")
                || line.starts_with("export")
                    && line.contains(" from ")
                    && word_occurrences(line, &owner.name) > 0
        });
        if barrel {
            owner_stems.extend(ts_module_stems(relative)?);
        }
    }
    // Every plain call in `text` (with the lines `blank` names emptied) must
    // fill the position; any other reference refuses.
    let calls_all_fill = |text: &str, blank: &dyn Fn(usize, &str) -> bool| {
        let rest: String = text
            .lines()
            .enumerate()
            .map(|(index, line)| if blank(index + 1, line) { "" } else { line })
            .collect::<Vec<_>>()
            .join("\n");
        let masked = ts_mask_literals_and_comments(&rest);
        word_occurrences(&masked, &owner.name) == 0
            || (references_are_calls(&masked, &owner.name, &[])
                && ts_calls_at_code_references(&rest, &masked, &owner.name)
                    .is_some_and(|calls| calls.iter().all(|arguments| fills(arguments))))
    };
    for (relative, text) in &texts {
        let relative = *relative;
        let text = text.as_str();
        if test_files.contains(&relative) {
            // An owner declared in a related test file would skip the
            // owner-module checks below (#16970 review).
            if relative == owner.file.as_path() {
                return None;
            }
            // A sibling test, hook or helper in a related test file may call
            // the owner without being a related candidate: every call in the
            // file outside its import lines must fill the position.
            // A loader, a computed key or an import alias names the owner
            // where this text scan cannot follow it.
            if text.contains("require(")
                || text.contains("import(")
                || ts_names_by_quoted_key(text, &owner.name)
            {
                return None;
            }
            // Any renaming import (`import { Other as Counter }`,
            // `import * as Counter`) refuses here too, so `new Counter()` in
            // a related test names the owner's class (#16970 review).
            let import_lines = static_import_lines(text)?;
            let import_line = |number: usize, _: &str| import_lines.contains(&number);
            if !calls_all_fill(text, &import_line) {
                return None;
            }
            continue;
        }
        if relative == owner.file.as_path() {
            // A default export is imported under any name, and an aliased
            // re-export renames the owner: callers this scan cannot name.
            if text.lines().any(|line| {
                let line = line.trim_start();
                line.starts_with("export default") && word_occurrences(line, &owner.name) > 0
                    || is_reexport(line) && line.contains(" as ")
            }) {
                return None;
            }
            // A computed key (`this['inc']()`, `m['pick']()`) calls the owner
            // where the masked text scan cannot see it (#16970 review).
            if ts_names_by_quoted_key(text, &owner.name) {
                return None;
            }
            // A base class, often a library's, may call the method as
            // `this.run()` where no workspace file names it (#16970 review).
            if method_owner && ts_owner_class_extends(text, owner.class_name.as_deref()) {
                return None;
            }
            // Blank only the declaration line, which names the owner once;
            // a recursive call in the body must fill the position too.
            let declaration = text.lines().nth(owner.start_line.saturating_sub(1))?;
            if word_occurrences(&ts_mask_literals_and_comments(declaration), &owner.name) != 1 {
                return None;
            }
            let start_line = owner.start_line;
            let blank = |number: usize, line: &str| number == start_line || is_reexport(line);
            if !calls_all_fill(text, &blank) {
                return None;
            }
            continue;
        }
        // A CommonJS `require`, a dynamic `import()` or a mock loader's
        // `requireActual` / `importActual` of the owner's module binds a
        // namespace whose members this scan cannot follow
        // (`Object.values(require('./def'))`, #15393 review). The whole file
        // is checked, so a loader call split across lines still refuses.
        let loads_module = ["require(", "import(", "requireActual(", "importActual("]
            .iter()
            .any(|loader| text.contains(loader));
        let names_module = |stem: &String| {
            ['/', '\'', '"', '`']
                .iter()
                .any(|lead| text.contains(&format!("{lead}{stem}")))
        };
        if loads_module && owner_stems.iter().any(names_module) {
            return None;
        }
        // A namespace object can reach the owner under a computed key, and a
        // re-export that renames the owner hides its callers.
        if text.lines().any(|line| {
            let line = line.trim_start();
            (line.starts_with("import") || line.starts_with("export")) && line.contains("* as ")
        }) {
            return None;
        }
        // A re-export that renames the owner hides its callers.
        if text.lines().any(|line| {
            is_reexport(line) && word_occurrences(line, &owner.name) > 0 && line.contains(" as ")
        }) {
            return None;
        }
        let named = text
            .lines()
            .filter(|line| !is_reexport(line))
            .any(|line| word_occurrences(line, &owner.name) > 0);
        if named {
            return None;
        }
    }
    observed.sort();
    observed.dedup();
    Some(TsUnusedDefault {
        parameter: change.name,
        edit: change.edit,
        observed: format!(
            "observed `{}` calls: {}",
            owner.name,
            observed
                .iter()
                .map(|call| format!("`{call}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    })
}

/// `true` when, on a masked line, the text after the last `keyword` is one
/// string literal and an optional `;`: masking blanks a literal's contents,
/// so a quote inside it never ends the check early.
fn ts_statement_ends_at_specifier(masked_line: &str, keyword: &str) -> bool {
    let Some(at) = masked_line.rfind(keyword) else {
        return false;
    };
    let rest = masked_line[at + keyword.len()..].trim();
    let rest = rest.strip_suffix(';').unwrap_or(rest).trim_end();
    let mut chars = rest.chars();
    let (Some(open), Some(close)) = (chars.next(), chars.next_back()) else {
        return false;
    };
    matches!(open, '\'' | '"') && open == close && !chars.as_str().contains(['\'', '"', '`'])
}

/// The names a module specifier can use for `file`: its stem, and its
/// directory for an `index` file. `None` when either is unreadable.
fn ts_module_stems(file: &Path) -> Option<Vec<String>> {
    let stem = file
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())?
        .to_string();
    let mut stems = vec![stem];
    if stems[0] == "index" {
        let directory = file
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())?;
        stems.push(directory.to_string());
    }
    Some(stems)
}

/// The 1-based lines of the file's static `import ... from '...'`
/// statements, each gathered whole across lines. `None` when a statement
/// renames a binding (`as`, which also covers `* as ns`) or never closes:
/// a renamed owner has callers this text scan cannot name.
fn static_import_lines(text: &str) -> Option<Vec<usize>> {
    // Statement starts are read on masked text, so `import` inside a
    // comment or a template never opens one.
    let masked_text = ts_mask_literals_and_comments(text);
    if masked_text.lines().count() != text.lines().count() {
        return None;
    }
    let mut lines = Vec::new();
    let mut statement: Option<String> = None;
    for (index, masked_line) in masked_text.lines().enumerate() {
        let starts = statement.is_none()
            && masked_line
                .trim_start()
                .strip_prefix("import")
                .is_some_and(|rest| rest.starts_with([' ', '{', '*']));
        if statement.is_none() && !starts {
            continue;
        }
        lines.push(index + 1);
        let mut gathered = statement.take().unwrap_or_default();
        gathered.push(' ');
        gathered.push_str(masked_line.trim());
        let specifier_here = masked_line.contains(" from ")
            || masked_line.contains("}from")
            || masked_line.trim_start().starts_with("from ")
            || (starts && !masked_line.contains('{') && !masked_line.contains(" as "));
        if !specifier_here {
            statement = Some(gathered);
            continue;
        }
        // The statement must end on this line at its specifier: code after
        // it would be blanked with the import.
        // Only the specifier may follow `from` (or `import` for a
        // side-effect import): `...'./def'; const x = pick('y');` would hide
        // a call behind a closing quote (#15581 review).
        let keyword = if masked_line.contains("from") {
            "from"
        } else {
            "import"
        };
        if !ts_statement_ends_at_specifier(masked_line, keyword) {
            return None;
        }
        if word_occurrences(&gathered, "as") > 0 {
            return None;
        }
    }
    statement.is_none().then_some(lines)
}

/// Positive evidence is deliberately narrower than the guard-exclusion rule:
/// both the owner and test must have a fully straight-line admitted shape.
fn ts_selected_switch_return(context: &TsPostLadderContext<'_>) -> bool {
    if context.candidates.len() != 1 {
        return false;
    }
    let Some(root) = context.workspace_root else {
        return false;
    };
    let owner = context.owner;
    let Some(source) = owner.source_text.as_deref() else {
        return false;
    };
    let Some(module) = super::bounded_read::read_workspace_sources_capped(
        root,
        std::slice::from_ref(&owner.file),
        super::bounded_read::ts_file_read_limit(),
        super::bounded_read::ts_workspace_read_budget(),
    )
    .sources
    .remove(&owner.file) else {
        return false;
    };
    if !super::switch_return_witness::module_admits_owner(&owner.file, &module, source, &owner.name)
    {
        return false;
    }
    let Some((label, old, new)) = super::switch_return_witness::selected_label(
        owner,
        context.line,
        context.line_text,
        context.old_line_text,
    ) else {
        return false;
    };
    context.candidates.iter().any(|candidate| {
        let test = candidate.test;
        if !matches!(
            candidate.relation,
            TypeScriptRelationKind::ImportedOwnerCall | TypeScriptRelationKind::DirectOwnerCall
        ) || test
            .scope_bindings
            .iter()
            .any(|binding| [owner.name.as_str(), "test", "expect"].contains(&binding.name.as_str()))
            || test
                .written_locals_in_file
                .iter()
                .any(|name| [owner.name.as_str(), "test", "expect"].contains(&name.as_str()))
            || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        {
            return false;
        }
        let imports = &test.imports_in_file;
        if imports.len() != 3 {
            return false;
        }
        let has_vitest = |name: &str| {
            imports.iter().any(|import| {
                import.source == "vitest"
                    && !import.namespace
                    && import.local == name
                    && import.imported.as_deref() == Some(name)
            })
        };
        if !has_vitest("test") || !has_vitest("expect") {
            return false;
        }
        let Some(import) = imports.iter().find(|import| {
            !import.namespace
                && import.local == owner.name
                && import.imported.as_deref() == Some(owner.name.as_str())
        }) else {
            return false;
        };
        import_source_matches_owner(
            import,
            &test.file,
            owner,
            context.alias_map,
            context.workspace_root,
        ) && super::switch_return_witness::direct_test_call(
            test,
            root,
            &owner.name,
            &label,
            &import.source,
            old,
            new,
        )
    })
}

/// RIPR-SPEC-0246 rule 3: why no observed owner call can see the spread
/// override, or `None` when one can, or when no call is observed at all (the
/// ladder's reading stands). A call can see it when its argument for the
/// spread parameter is an object literal, inline or bound once by `const`
/// in the test, that lacks the key or holds another literal there.
pub(crate) fn ts_spread_override_unseen(
    change: &SpreadOverride,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<&'static str> {
    let index = owner.params.iter().position(|p| p == &change.subject)?;
    if !owner.source_text.as_deref().is_some_and(|source| {
        ts_parameter_is_stable(source, &change.subject)
            && masked_owner_body(source)
                .is_some_and(|body| !ts_members_written(&body, &change.subject, true))
    }) {
        return None;
    }
    let (mut carries, mut unknown) = (false, false);
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        if local_identifier_declared_in_test_body(&candidate.test.body_text, &owner.name) {
            continue;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(candidate.test, owner, alias_map, workspace_root);
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        let qualified: Vec<String> = receivers
            .iter()
            .map(|receiver| format!("{receiver}.{}", owner.name))
            .collect();
        let callees: Vec<&str> = names
            .iter()
            .copied()
            .chain(qualified.iter().map(String::as_str))
            .collect();
        for assertion in &candidate.test.assertions {
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank() {
                continue;
            }
            let whole = matches!(
                assertion.oracle_kind,
                OracleKind::ExactValue | OracleKind::WholeObjectEquality | OracleKind::Snapshot
            )
            .then(|| {
                ts_observed_owner_call_arguments(
                    candidate.test,
                    assertion,
                    &names,
                    owner,
                    &receivers,
                )
            })
            .flatten();
            // A strong pin on the key itself (`owner(cfg).ok`) also tells the
            // versions apart when its input lacks the field; on any other
            // input it neither witnesses nor observes the whole result.
            let (arguments, member) = match whole {
                Some(arguments) => (arguments, false),
                None => match assertion
                    .observed_expression
                    .as_deref()
                    .and_then(|observed| {
                        ts_owner_call_member_arguments(
                            observed,
                            &names,
                            owner,
                            &receivers,
                            &change.key,
                        )
                    }) {
                    Some(arguments) => (arguments, true),
                    None => continue,
                },
            };
            let object = arguments.get(index).and_then(|argument| {
                let argument = argument.trim();
                if argument.starts_with('{') {
                    Some(argument.to_string())
                } else {
                    ts_test_local_object(&candidate.test.body_text, argument, &callees)
                }
            });
            match object.map_or(OverrideInput::Unknown, |object| change.input(&object)) {
                OverrideInput::Differs => return None,
                _ if member => {}
                OverrideInput::Carries => carries = true,
                OverrideInput::Unknown => unknown = true,
            }
        }
    }
    match (carries, unknown) {
        (true, false) => {
            Some("every tested input already carries it, so both versions return the same value")
        }
        (_, true) => Some(
            "no tested input is shown to lack it, so no test is shown to tell the versions apart",
        ),
        (false, false) => None,
    }
}

/// #15357: the missing check for a changed `??` default (`const x = o.p ?? 1;`
/// edited to another literal) when the source shows that every observed owner
/// call passes `p` explicitly, so none reaches the default: call the owner
/// without `p`. Fail-closed through `ts_nullish_operand_unreached`, which
/// refuses unreadable arguments, calls that omit or may drop `p`, and owners
/// whose parameter has a non-empty default.
pub(crate) fn ts_unexercised_default_discriminator(
    owner: &TypeScriptOwner,
    change: &NullishChainChange,
    line: usize,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    flow_sink: Option<&FlowSinkFact>,
) -> Option<MissingDiscriminatorFact> {
    let (prop, default) = change.changed_default()?;
    if !ts_nullish_operand_unreached(change, owner, candidates, alias_map, workspace_root) {
        return None;
    }
    Some(MissingDiscriminatorFact {
        value: format!(
            "call `{}` without `{prop}` and assert the result of the `{default}` default",
            owner.name
        ),
        reason: format!(
            "every call read under a strong assertion passes `{prop}`, so the changed default at line {line} is not exercised there"
        ),
        flow_sink: flow_sink.cloned(),
        shape: crate::domain::DiscriminatorShape::Other,
        drafted_boundary: None,
    })
}

/// The position of the `??` subject parameter and whether it defaults to
/// exactly `{}`, when an omitted or `undefined` argument reaches the body as
/// nullish and the body never rebinds or mutates the parameter. `None`
/// refuses: unreadable list, a non-empty default, or an unstable parameter.
fn ts_nullish_subject_readable(
    change: &NullishChainChange,
    owner: &TypeScriptOwner,
) -> Option<(usize, bool)> {
    let index = owner.params.iter().position(|p| p == &change.subject)?;
    let source = owner.source_text.as_deref()?;
    if parameter_may_have_default(source, &change.subject)
        || !ts_parameter_is_stable(source, &change.subject)
        || !masked_owner_body(source)
            .is_some_and(|body| !ts_members_written(&body, &change.subject, true))
    {
        return None;
    }
    Some((
        index,
        parameter_has_empty_object_default(source, &change.subject),
    ))
}

/// #19024: a changed `??` default (`const x = o.p ?? <literal>;` edited to
/// another literal) that a related test applies and pins. The witness is an
/// owner call with `p` provably omitted (no options argument, or an inline
/// object literal with no such key and no spread) whose whole result a strong
/// exact-value assertion compares with a literal. Fail-closed: an explicit
/// option, options passed as a variable, a spread, a projection or truthiness
/// check of the result, a discarded result, and an owner whose changed
/// statement is not a top-level `return`/`const` that reaches the first
/// top-level `return` (`omitted_default_flow`) refuse. Static evidence only: the old and new results are
/// not evaluated, so the literal is a presence pin, not an evaluated one.
fn ts_omitted_default_witness(
    change: &NullishChainChange,
    line_text: &str,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<String> {
    let (prop, default) = change.changed_default()?;
    let (index, empty_object_default) = ts_nullish_subject_readable(change, owner)?;
    // Owner side: the changed statement runs on every completed call and its
    // value reaches the returned result (top-level `return` or `const` read in
    // the first top-level `return`; see `omitted_default_flow`).
    if !super::omitted_default_flow::default_reaches_result(
        owner.source_text.as_deref()?,
        line_text,
        &owner.params,
    ) {
        return None;
    }
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        if local_identifier_declared_in_test_body(&candidate.test.body_text, &owner.name) {
            continue;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(candidate.test, owner, alias_map, workspace_root);
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        for assertion in &candidate.test.assertions {
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
                || !matches!(
                    assertion.oracle_kind,
                    OracleKind::ExactValue | OracleKind::WholeObjectEquality
                )
                || assertion.expected_value_or_variant.is_none()
                || assertion.has_dynamic_matcher_arg
            {
                continue;
            }
            let Some(arguments) = ts_observed_owner_call_arguments(
                candidate.test,
                assertion,
                &names,
                owner,
                &receivers,
            ) else {
                continue;
            };
            // Only provable omission counts: no argument at the position, or
            // an inline literal. A variable, `undefined`, call or spread
            // stays unread here.
            let omitted = match arguments.get(index).map(|argument| argument.trim()) {
                None => empty_object_default.then(|| "{}".to_string()),
                Some(argument) if argument.starts_with('{') => Some(argument.to_string()),
                Some(_) => None,
            };
            if arguments.len() > index + 1
                || arguments.iter().any(|argument| argument.contains("..."))
                || omitted.is_none_or(|object| change.input(&object) != ChainInput::Differs)
            {
                continue;
            }
            return Some(format!(
                "The related test `{}` ({}:{}) calls `{}` without `{prop}` and compares the whole result with `{}`, so the changed `{default}` default applies there and an exact assertion observes the result (old and new results are not evaluated).",
                candidate.test.name,
                candidate.test.file.display(),
                assertion.line,
                owner.name,
                assertion.expected_value_or_variant.as_deref().unwrap_or("")
            ));
        }
    }
    None
}

/// RIPR-SPEC-0246 rule 5: `true` when at least one owner call has its whole
/// result observed by a strong assertion, every such call's argument is
/// readable, and none reaches the changed `??` operand with a differing value.
fn ts_observed_inputs_miss_nullish_change(
    returned_line: Option<&str>,
    change: &NullishChainChange,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let Some((index, empty_object_default)) = ts_nullish_subject_readable(change, owner) else {
        return false;
    };
    let mut observed = false;
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        if local_identifier_declared_in_test_body(&candidate.test.body_text, &owner.name) {
            continue;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(candidate.test, owner, alias_map, workspace_root);
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        let qualified: Vec<String> = receivers
            .iter()
            .map(|receiver| format!("{receiver}.{}", owner.name))
            .collect();
        let callees: Vec<&str> = names
            .iter()
            .copied()
            .chain(qualified.iter().map(String::as_str))
            .collect();
        for assertion in &candidate.test.assertions {
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
                || !matches!(
                    assertion.oracle_kind,
                    OracleKind::ExactValue | OracleKind::WholeObjectEquality | OracleKind::Snapshot
                )
            {
                continue;
            }
            let Some(arguments) = ts_observed_owner_call_arguments(
                candidate.test,
                assertion,
                &names,
                owner,
                &receivers,
            ) else {
                continue;
            };
            observed = true;
            let Some(argument) = arguments.get(index).map(|argument| argument.trim()) else {
                return false;
            };
            // `p = {}` binds `{}` for an explicit `undefined`, so its
            // inherited members stay readable (#15357).
            let object = if argument == "undefined" && empty_object_default {
                Some("{}".to_string())
            } else if argument.starts_with('{') || argument == "undefined" || argument == "null" {
                Some(argument.to_string())
            } else {
                ts_test_local_object(&candidate.test.body_text, argument, &callees)
            };
            match object.map_or(ChainInput::Unknown, |object| change.input(&object)) {
                ChainInput::Unreached => {}
                ChainInput::Unknown
                    if returned_line.is_some_and(|line| {
                        change.copied_input_skips_default(candidate.test, argument, owner, line)
                    }) => {}
                ChainInput::Differs | ChainInput::Unknown => return false,
            }
        }
    }
    observed
}

/// Missing-input guidance still requires a direct argument. Only the exposure
/// check can use a verified copy from a local object literal (#19250).
pub(crate) fn ts_nullish_operand_unreached(
    change: &NullishChainChange,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    ts_observed_inputs_miss_nullish_change(
        None,
        change,
        owner,
        candidates,
        alias_map,
        workspace_root,
    )
}

/// What the observed owner calls show about the RIPR-SPEC-0248 rule 1 term.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DroppedTermWitness {
    /// The term folds to a non-zero number for one observed call.
    NonZero,
    /// The term folds to 0 for every observed call, and at least one exists.
    Zero,
    /// Some observed call leaves the term unfolded, and none folds non-zero.
    Unknown,
    /// Only calls that may take an earlier `return` / `throw` fold non-zero
    /// (#18186): the changed line is not shown to run for them.
    EarlyExit,
}

/// RIPR-SPEC-0248 rule 1: fold `term` for the arguments of every owner call
/// whose whole result a strong assertion of an oracle relation observes
/// (`owner(...)`, `ns.owner(...)`, or a local bound once to that call). A parameter is bound to
/// its numeric literal argument only when the owner body never rebinds it; a
/// constant-shaped name reads the owner module's integer `const`. Calls,
/// members and anything else unbound fail the fold.
pub(crate) fn ts_dropped_term_witness(
    term: &str,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    line: usize,
    line_text: &str,
) -> DroppedTermWitness {
    use super::guard_entry_guard::{
        CallInputs, call_may_exit_early, early_exits_before, parameter_defaults, parameter_shapes,
    };
    // #18186: a call that may take an earlier `return` / `throw` does not
    // reach the changed line, so its non-zero term witnesses nothing. `None`
    // (an exit this reader cannot bound) counts as "may exit".
    let exits = owner
        .source_text
        .as_deref()
        .map(|source| early_exits_before(source, owner.start_line, line, line_text))
        .unwrap_or(None);
    let signature = owner.source_text.as_deref().and_then(|source| {
        if owner.params.is_empty() {
            let shapes = parameter_shapes(source)?;
            Some((shapes.names, shapes.defaults, shapes.options))
        } else {
            let defaults = parameter_defaults(source, &owner.params)?;
            Some((owner.params.clone(), defaults, Vec::new()))
        }
    });
    let mut early_exit = false;
    let constants: Vec<(String, f64)> = term
        .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
        .filter(|word| is_constant_shaped_operand(word) && !owner.params.iter().any(|p| p == word))
        .filter_map(|word| {
            let value = ts_owner_module_constant_value(word, owner, workspace_root)?;
            Some((word.to_string(), value.parse::<f64>().ok()?))
        })
        .collect();
    // Stability depends only on the owner, so it is read once per parameter.
    let stable: Vec<bool> = owner
        .params
        .iter()
        .map(|name| {
            owner
                .source_text
                .as_deref()
                .is_some_and(|source| ts_parameter_is_stable(source, name))
        })
        .collect();
    let (mut zero, mut unknown) = (false, false);
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        if local_identifier_declared_in_test_body(&candidate.test.body_text, &owner.name) {
            continue;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(candidate.test, owner, alias_map, workspace_root);
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        for assertion in &candidate.test.assertions {
            // A value matcher sees the returned value; an error matcher
            // (`rejects.toThrow`) sees only that the call fails.
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
                || !matches!(
                    assertion.oracle_kind,
                    OracleKind::ExactValue | OracleKind::WholeObjectEquality | OracleKind::Snapshot
                )
            {
                continue;
            }
            // Only an assertion on the call's whole result sees the term:
            // `quote(6000, 5).tier` does not. In `price(price(6000, 0), 7)`
            // the outer call's arguments are the asserted result's.
            let arguments = ts_observed_owner_call_arguments(
                candidate.test,
                assertion,
                &names,
                owner,
                &receivers,
            );
            let argument_lists: Vec<Vec<String>> = arguments.into_iter().collect();
            for arguments in argument_lists {
                let arguments = substitute_constant_arguments(
                    arguments,
                    candidate.test,
                    owner,
                    alias_map,
                    workspace_root,
                );
                // String amendment (#17784): a non-numeric string literal
                // bound to the term's own parameter changes the result.
                if ts_string_argument_witnesses_term(term, &owner.params, &stable, &arguments) {
                    return DroppedTermWitness::NonZero;
                }
                let mut bindings = constants.clone();
                for (index, name) in owner.params.iter().enumerate() {
                    let value = arguments
                        .get(index)
                        .and_then(|argument| numeric_literal_value(argument))
                        .and_then(|value| value.parse::<f64>().ok());
                    if let Some(value) = value
                        && stable.get(index).copied().unwrap_or(false)
                    {
                        bindings.push((name.clone(), value));
                    }
                }
                match fold_numeric_expression(term, &bindings).or_else(|| {
                    ts_fold_same_module_call_term(term, owner, &bindings, workspace_root)
                }) {
                    // A double sum absorbs an addend below 2^-52 of its
                    // magnitude (`6499 + 1e-13 === 6499`). A term of at least
                    // 1e-6 changes every sum below about 4.5e9.
                    Some(value) if value.abs() >= 1e-6 => {
                        let may_exit = match (&exits, &signature, owner.source_text.as_deref()) {
                            (Some(exits), _, _) if exits.is_empty() => false,
                            (Some(exits), Some((params, defaults, options)), Some(source)) => {
                                call_may_exit_early(
                                    &CallInputs {
                                        owner_source: source,
                                        params,
                                        defaults,
                                        options,
                                        arguments: &arguments,
                                        test_file: &candidate.test.file,
                                    },
                                    exits,
                                )
                            }
                            _ => true,
                        };
                        if !may_exit {
                            return DroppedTermWitness::NonZero;
                        }
                        early_exit = true;
                    }
                    Some(_) => zero = true,
                    None => unknown = true,
                }
            }
        }
    }
    if early_exit {
        DroppedTermWitness::EarlyExit
    } else if zero && !unknown {
        DroppedTermWitness::Zero
    } else {
        DroppedTermWitness::Unknown
    }
}

/// #16969: the old and new expression of a changed line that is the whole
/// expression an owner returns: a one-line `return <expression>;` (or the
/// multi-line `return` reading rule 18 shares), or the body of an
/// expression-bodied arrow owner written on the changed line (after `=>`)
/// or on the owner's last line right after a line ending in `=>`.
fn ts_changed_whole_return_expressions(
    context: &TsPostLadderContext<'_>,
    old_line_text: &str,
) -> Option<(String, String)> {
    let owner = context.owner;
    if let Some(found) = changed_return_expressions(
        context.line,
        context.line_text,
        Some(old_line_text),
        owner,
        context.workspace_root,
    ) {
        return Some(found);
    }
    let source = owner.source_text.as_deref()?;
    if owner.params.is_empty() || !ts_owner_is_expression_bodied_arrow(source) {
        return None;
    }
    let lines = owner_source_lines(owner, context.workspace_root)?;
    let changed = context.line.checked_sub(owner.start_line)?;
    if changed + 1 != lines.len() {
        return None;
    }
    let body = |text: &str| -> Option<String> {
        let text = text.trim();
        let text = text.strip_suffix(';').unwrap_or(text).trim_end();
        let expression = if changed == 0 {
            let masked = ts_mask_keeping_byte_offsets(text);
            let at = masked.find("=>")?;
            text.get(at + 2..)?.trim()
        } else {
            text
        };
        (!expression.is_empty()).then(|| expression.to_string())
    };
    if changed > 0 {
        let head = lines[..changed].join("\n");
        if !ts_mask_literals_and_comments(&head)
            .trim_end()
            .ends_with("=>")
        {
            return None;
        }
    }
    Some((body(old_line_text)?, body(context.line_text)?))
}

/// #18872: `true` when the changed line is the whole expression the owner
/// returns on every call and the added or dropped span sits where nothing
/// folds the sum away (`ts_term_span_reaches_value`).
fn ts_dropped_term_reaches_result(context: &TsPostLadderContext<'_>) -> bool {
    let owner = context.owner;
    let Some(old) = context.old_line_text else {
        return false;
    };
    if context.line == owner.start_line
        && owner.end_line == owner.start_line
        && let (Some(old_expression), Some(new_expression)) = (
            ts_one_line_returned_expression(old),
            ts_one_line_returned_expression(context.line_text),
        )
    {
        return ts_term_span_reaches_value(&old_expression, &new_expression);
    }
    // #20152: inside a callback the term reaches the result only when a
    // tested call is shown to run it.
    if ts_changed_line_callback(context.line, owner, context.workspace_root).is_some() {
        return ts_return_change_witnessed(context, old, |_, _, _| true);
    }
    let Some((old_expression, new_expression)) = ts_changed_whole_return_expressions(context, old)
    else {
        return false;
    };
    (changed_return_runs_unconditionally(context.line, owner, context.workspace_root)
        || owner
            .source_text
            .as_deref()
            .is_some_and(ts_owner_is_expression_bodied_arrow))
        && ts_term_span_reaches_value(&old_expression, &new_expression)
}

/// #16969 / #17759: `true` when an observed owner call shows the dropped `&&` / `||`
/// operand deciding the result: a strong value assertion of an oracle
/// relation reads the whole result of an owner call whose literal arguments
/// make the old and the new returned expression evaluate to different
/// values. Anything the evaluator cannot decide (a call, a member, an
/// `instanceof`, a non-literal argument) is no witness, so the rule fails
/// closed toward `weakly_exposed`.
fn ts_return_change_witnessed(
    context: &TsPostLadderContext<'_>,
    old_line_text: &str,
    differs: impl Fn(&str, &str, &[String]) -> bool,
) -> bool {
    let owner = context.owner;
    let Some((old_expression, new_expression)) =
        ts_changed_whole_return_expressions(context, old_line_text)
    else {
        return false;
    };
    // #20152: a callback's `return` runs only when the call's input gives the
    // callback something to run on; each asserted call is asked below.
    let callback = ts_changed_line_callback(context.line, owner, context.workspace_root);
    let runs_every_call = callback.is_some()
        || changed_return_runs_unconditionally(context.line, owner, context.workspace_root)
        || owner
            .source_text
            .as_deref()
            .is_some_and(ts_owner_is_expression_bodied_arrow);
    if !runs_every_call {
        return false;
    }
    // A statement after the opening brace on the declaration line may
    // rebind a parameter (`function f(a, b) { a = false;`), so the call
    // arguments would not be the values the returned expression reads.
    // `evaluable_return_lines` skips that line; check it here.
    if context.line > owner.start_line {
        let Some(lines) = owner_source_lines(owner, context.workspace_root) else {
            return false;
        };
        let declaration = lines
            .first()
            .and_then(|line| line.split_once('{'))
            .map_or("", |(_, rest)| rest);
        if owner
            .params
            .iter()
            .any(|param| identifier_written_in(declaration, param))
        {
            return false;
        }
    }
    context
        .candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .filter(|candidate| {
            !local_identifier_declared_in_test_body(&candidate.test.body_text, &owner.name)
        })
        .any(|candidate| {
            let receivers = unshadowed_owner_namespace_receivers(
                candidate.test,
                owner,
                context.alias_map,
                context.workspace_root,
            );
            // The owner's bare name counts only when no import binds it to
            // something else (`import { f as real } from owner` beside
            // `import { f } from other`), as in the snapshot subject check.
            let bare_is_unrelated = owner_name_shadowed_by_unrelated_import(
                candidate.test,
                owner,
                context.alias_map,
                context.workspace_root,
            );
            let names: Vec<&str> =
                ts_owner_call_names(candidate, owner, context.alias_map, context.workspace_root)
                    .into_iter()
                    .filter(|name| !(bare_is_unrelated && *name == owner.name.as_str()))
                    .filter(|name| {
                        !local_identifier_declared_in_test_body(&candidate.test.body_text, name)
                    })
                    .collect();
            candidate.test.assertions.iter().any(|assertion| {
                assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                    && matches!(
                        assertion.oracle_kind,
                        OracleKind::ExactValue
                            | OracleKind::WholeObjectEquality
                            | OracleKind::Snapshot
                    )
                    && ts_observed_owner_call_arguments(
                        candidate.test,
                        assertion,
                        &names,
                        owner,
                        &receivers,
                    )
                    .is_some_and(|arguments| {
                        callback.as_ref().is_none_or(|callback| {
                            callback.returns_to_owner(&owner.file, &arguments)
                        }) && differs(&old_expression, &new_expression, &arguments)
                    })
            })
        })
}

/// #17759: `true` when the collapsed conditional is the whole returned
/// expression and the literal `arguments` make its condition select the
/// removed arm, where the removed and the kept arm evaluate differently.
fn ts_collapsed_arm_witnessed(
    collapsed: &CollapsedTernary,
    old_expression: &str,
    owner: &TypeScriptOwner,
    arguments: &[String],
) -> bool {
    let squash = ts_squash_code_whitespace;
    let (consequent, alternate) = if collapsed.kept_consequent {
        (&collapsed.kept_arm, &collapsed.removed_arm)
    } else {
        (&collapsed.removed_arm, &collapsed.kept_arm)
    };
    if squash(old_expression)
        != squash(&format!(
            "{} ? {consequent} : {alternate}",
            collapsed.condition
        ))
    {
        return false;
    }
    literal_eval::collapsed_arm_differs(
        &owner.file,
        (
            &collapsed.condition,
            &collapsed.removed_arm,
            &collapsed.kept_arm,
        ),
        !collapsed.kept_consequent,
        &owner.params,
        arguments,
    ) == Some(true)
}

/// RIPR-SPEC-0258 rule 3: `true` only when the snapshot's asserted subject is
/// the whole result of one owner call, or a local bound once to it. Allowlist:
/// anything else (an unrelated value, a member or call on the result, a spy's
/// recorded calls) is not read and earns no snapshot credit.
///
/// A free-function owner is called as `owner(..)` (or through a namespace
/// receiver or rename local). A method owner is called as `<receiver>.m(..)`
/// where the receiver is a local the test constructs from the owner's class
/// and uses only as `<receiver>.<member>(..)`. A bound local must be read only
/// by its declaration and by `expect(<local>)`, so a destructuring or loop
/// binding that rewrites it, or any escape, refuses.
fn ts_snapshot_subject_is_owner_result(
    candidate: &TypeScriptRelatedCandidate<'_>,
    assertion: &TypeScriptAssertion,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    let test = candidate.test;
    let Some(observed) = assertion.observed_expression.as_deref() else {
        return false;
    };
    let observed = observed.trim();
    let owned_names: Vec<String>;
    let receivers: Vec<String>;
    let names: Vec<&str>;
    if matches!(owner.owner_kind, OwnerKind::Method | OwnerKind::ClassMethod) {
        let constructors =
            constructor_names_for_method_owner(test, owner, alias_map, workspace_root);
        let constructed = receiver_names_for_constructor_calls(&test.body_text, &constructors);
        // The class is only constructed (`new Class(..)`), never patched
        // through its prototype or passed on, so the method is the owner's.
        let class_untouched = ts_identifier_is_absent(&test.body_text, "prototype")
            && constructors
                .iter()
                .filter(|name| !name.contains('.'))
                .all(|name| {
                    ts_identifier_is_absent(&test.body_text, name)
                        || ts_identifier_uses_all(&test.body_text, name, |before, after| {
                            before.trim_end().ends_with("new")
                                && after.trim_start().starts_with('(')
                        })
                });
        // Each receiver has exactly one declaration (no inner redeclaration,
        // parameter, catch or loop binding of the name) and is read only as
        // `<receiver>.<member>(..)`, so nothing rebinds it or replaces the
        // method.
        owned_names = constructed
            .iter()
            .filter(|receiver| {
                class_untouched
                    && ts_receiver_is_constructed_once(&test.body_text, receiver, &constructors)
            })
            .map(|receiver| format!("{receiver}.{}", owner.name))
            .collect();
        receivers = Vec::new();
        names = owned_names.iter().map(String::as_str).collect();
    } else {
        if local_identifier_declared_in_test_body(&test.body_text, &owner.name) {
            return false;
        }
        receivers = unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        // The owner's bare name counts only when no import binds it to
        // something else (`import { enqueue as real } from owner` beside
        // `import { enqueue } from other` leaves `enqueue(..)` unrelated),
        // and no name the test redeclares locally counts.
        let bare_is_unrelated =
            owner_name_shadowed_by_unrelated_import(test, owner, alias_map, workspace_root);
        names = ts_owner_call_names(candidate, owner, alias_map, workspace_root)
            .into_iter()
            .filter(|name| !(bare_is_unrelated && *name == owner.name.as_str()))
            .filter(|name| !local_identifier_declared_in_test_body(&test.body_text, name))
            .collect();
    }
    if names.is_empty() {
        return false;
    }
    if ts_whole_owner_call_arguments(observed, &names, owner, &receivers).is_some() {
        return true;
    }
    ts_single_declaration_uses(&test.body_text, observed, |before, after| {
        ts_use_is_expect_argument(before, after)
    }) && names.iter().any(|name| {
        ts_observed_local_owner_call_arguments(test, assertion, name, &receivers).is_some()
    })
}

/// `true` when every whole-word occurrence of `ident` in `body`'s code (not in
/// a string or comment, and not a member segment `x.ident`) satisfies
/// `allowed(text before, text after)`, and there is at least one. A spread
/// `...ident` is refused, since `({ ...ident } = ..)` binds it.
fn ts_identifier_uses_all(body: &str, ident: &str, allowed: impl Fn(&str, &str) -> bool) -> bool {
    let is_ident_char = |c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '$';
    if ident.is_empty() || !ident.chars().all(is_ident_char) {
        return false;
    }
    let masked = ts_mask_literals_and_comments(body);
    let mut seen = false;
    for (at, _) in masked.match_indices(ident) {
        let (Some(before), Some(after)) = (masked.get(..at), masked.get(at + ident.len()..)) else {
            return false;
        };
        if before.chars().next_back().is_some_and(is_ident_char)
            || after.chars().next().is_some_and(is_ident_char)
        {
            continue;
        }
        let before_trimmed = before.trim_end();
        if before_trimmed.ends_with("..") {
            return false;
        }
        if before_trimmed.ends_with('.') {
            continue;
        }
        if !allowed(before, after) {
            return false;
        }
        seen = true;
    }
    seen
}

/// `true` when `ident` has exactly one declaration (`const|let|var ident =`) in
/// the body's code and every other use satisfies `other_use`. A second
/// declaration of the name in any scope, a parameter, a `catch` or loop binding,
/// a destructuring or any assignment makes it refuse.
fn ts_single_declaration_uses(
    body: &str,
    ident: &str,
    other_use: impl Fn(&str, &str) -> bool,
) -> bool {
    let declarations = std::cell::Cell::new(0usize);
    ts_identifier_uses_all(body, ident, |before, after| {
        if ts_use_is_declaration(before, after) {
            declarations.set(declarations.get() + 1);
            true
        } else {
            other_use(before, after)
        }
    }) && declarations.get() == 1
}

/// `true` when `receiver` has exactly one declaration, whose initializer is
/// exactly `new <Class>(..)` for one of the owner's `constructors` (not a
/// conditional, logical, call-chain or other expression that merely contains
/// it), and every other use is `receiver.member(..)`.
fn ts_receiver_is_constructed_once(body: &str, receiver: &str, constructors: &[String]) -> bool {
    let declarations = std::cell::Cell::new(0usize);
    ts_identifier_uses_all(body, receiver, |before, after| {
        if ts_use_is_declaration(before, after) {
            declarations.set(declarations.get() + 1);
            ts_initializer_is_new_of(after, constructors)
        } else {
            ts_use_is_member_call(after)
        }
    }) && declarations.get() == 1
}

/// `after` is `= new <Class>(..)` for one of `constructors`, ended by `;`, the
/// end of the text, or a line break not continued by an operator.
fn ts_initializer_is_new_of(after: &str, constructors: &[String]) -> bool {
    let Some(rest) = after.trim_start().strip_prefix('=') else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix("new") else {
        return false;
    };
    if !rest.starts_with(char::is_whitespace) {
        return false;
    }
    let rest = rest.trim_start();
    let Some(open) = rest.find('(') else {
        return false;
    };
    let class = rest[..open].trim();
    if !constructors.iter().any(|name| name == class) {
        return false;
    }
    let mut depth = 0usize;
    let mut end = None;
    for (index, c) in rest[open..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end = Some(open + index + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(end) = end else {
        return false;
    };
    let trimmed = rest[end..].trim_start_matches([' ', '\t']);
    if trimmed.is_empty() || trimmed.starts_with(';') {
        return true;
    }
    if !trimmed.starts_with(['\n', '\r']) {
        return false;
    }
    trimmed
        .trim_start()
        .chars()
        .next()
        .is_none_or(|c| !".([`+-*/%<>=?&|,:!".contains(c))
}

/// `true` when `ident` occurs nowhere in the body's code as a whole word,
/// member segments (`x.ident`) included.
fn ts_identifier_is_absent(body: &str, ident: &str) -> bool {
    let is_ident_char = |c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '$';
    let masked = ts_mask_literals_and_comments(body);
    !masked.match_indices(ident).any(|(at, _)| {
        let before_ok = masked
            .get(..at)
            .and_then(|before| before.chars().next_back())
            .is_none_or(|c| !is_ident_char(c));
        let after_ok = masked
            .get(at + ident.len()..)
            .and_then(|after| after.chars().next())
            .is_none_or(|c| !is_ident_char(c));
        before_ok && after_ok
    })
}

/// `const|let|var <ident> = ` (a single `=`).
fn ts_use_is_declaration(before: &str, after: &str) -> bool {
    let before = before.trim_end();
    let keyword = ["const", "let", "var"].iter().any(|keyword| {
        before.strip_suffix(keyword).is_some_and(|rest| {
            !rest
                .chars()
                .next_back()
                .is_some_and(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '$')
        })
    });
    let after = after.trim_start();
    keyword && after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>")
}

/// `expect(<ident>)`.
fn ts_use_is_expect_argument(before: &str, after: &str) -> bool {
    before
        .trim_end()
        .strip_suffix('(')
        .is_some_and(|rest| rest.trim_end().ends_with("expect"))
        && after.trim_start().starts_with(')')
}

/// `.member(` straight after the identifier.
fn ts_use_is_member_call(after: &str) -> bool {
    after.strip_prefix('.').is_some_and(|rest| {
        let tail = rest.trim_start_matches(|c: char| {
            crate::analysis::is_name_letter(c) || c == '_' || c == '$'
        });
        tail.len() < rest.len() && tail.trim_start().starts_with('(')
    })
}

/// The value assertions of a related test that see the owner's returned
/// value: strong, and of an exact, whole-object or snapshot kind.
fn ts_is_value_assertion(assertion: &TypeScriptAssertion) -> bool {
    assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
        && matches!(
            assertion.oracle_kind,
            OracleKind::ExactValue | OracleKind::WholeObjectEquality | OracleKind::Snapshot
        )
}

/// `true` when `assertion` names the owner anywhere in its observed side.
fn ts_assertion_mentions_owner(
    assertion: &TypeScriptAssertion,
    names: &[&str],
    receivers: &[String],
) -> bool {
    assertion
        .observed_expression
        .as_deref()
        .is_some_and(|observed| {
            names
                .iter()
                .any(|name| !owner_call_arguments(observed, name, receivers).is_empty())
        })
}

/// How many owner calls `text` holds, counting nested ones, under every name
/// the related test uses for the owner.
fn ts_owner_calls_in(text: &str, names: &[&str], receivers: &[String]) -> usize {
    names
        .iter()
        .map(|name| owner_call_arguments(text, name, receivers).len())
        .sum()
}

/// How many times `text` names the owner as a whole identifier, call or not
/// (`.map(scaled)`, `scaled<number>(..)`, `other.scaled(..)`), on text whose
/// literals and comments are already masked (a test title may name the
/// owner). A mention the call counter cannot read must keep the credit.
fn ts_owner_mentions_in(text: &str, names: &[&str]) -> usize {
    let is_word = |c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '$';
    names
        .iter()
        .map(|name| {
            text.match_indices(name)
                .filter(|(at, _)| {
                    !text[..*at].chars().next_back().is_some_and(is_word)
                        && !text[at + name.len()..].chars().next().is_some_and(is_word)
                })
                .count()
        })
        .sum()
}

/// Keep the prior reading if a related test consumes a promise or iterator,
/// supplies the options argument, or uses the owner outside a direct assertion.
fn only_direct_omitted_option_calls(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    change: &super::returned_option_guard::Change,
) -> bool {
    !candidates.is_empty()
        && candidates.iter().all(|candidate| {
            let test = candidate.test;
            let body = ts_mask_literals_and_comments(&test.body_text);
            if !candidate.relation.uses_oracle()
                || body.contains("resolves")
                || body.contains("rejects")
            {
                return false;
            }
            let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
            let mut direct = 0;
            for assertion in &test.assertions {
                if !ts_assertion_mentions_owner(assertion, &names, &[]) {
                    continue;
                }
                let Some(actual) = assertion.observed_expression.as_deref() else {
                    return false;
                };
                if !ts_is_value_assertion(assertion)
                    || !assertion
                        .expected_value_or_variant
                        .as_deref()
                        .is_some_and(|expected| change.misses(expected))
                    || actual.trim_start().starts_with("await ")
                    || actual.contains("...")
                    || !ts_whole_owner_call_arguments(actual, &names, owner, &[])
                        .is_some_and(|args| args.len() <= change.parameter)
                {
                    return false;
                }
                direct += 1;
            }
            direct > 0 && ts_owner_mentions_in(&body, &names) == direct
        })
}

/// RIPR-SPEC-0248 rule 2: the changed line only rewrites one operator's
/// operands in place (`a * b` against `b * a`), every owner call of every
/// related test sits in a value assertion on its whole result, and each such
/// call passes `change.neutral` for the parameter the right operand reads,
/// which the owner never rebinds. An owner call outside those assertions
/// (setup, a local, a weak matcher), a call the reader cannot resolve or a
/// related test that does not call the owner directly keeps the credit.
fn ts_neutral_operand_hides(
    change: &NeutralOperandChange,
    context: &TsPostLadderContext<'_>,
) -> bool {
    let owner = context.owner;
    let Some(index) = owner
        .params
        .iter()
        .position(|name| *name == change.parameter)
    else {
        return false;
    };
    if !owner
        .source_text
        .as_deref()
        .is_some_and(|source| ts_parameter_is_stable(source, &change.parameter))
    {
        return false;
    }
    let mut seen = false;
    for candidate in context.candidates {
        if !matches!(
            candidate.relation,
            TypeScriptRelationKind::DirectOwnerCall
                | TypeScriptRelationKind::ImportAliasOwnerCall
                | TypeScriptRelationKind::ImportedOwnerCall
        ) || local_identifier_declared_in_test_body(&candidate.test.body_text, &owner.name)
        {
            return false;
        }
        let names =
            ts_owner_call_names(candidate, owner, context.alias_map, context.workspace_root);
        let receivers = unshadowed_owner_namespace_receivers(
            candidate.test,
            owner,
            context.alias_map,
            context.workspace_root,
        );
        let mut accounted = 0;
        for assertion in &candidate.test.assertions {
            if !ts_assertion_mentions_owner(assertion, &names, &receivers) {
                continue;
            }
            let Some(observed) = assertion.observed_expression.as_deref() else {
                return false;
            };
            let arguments = ts_observed_owner_call_arguments(
                candidate.test,
                assertion,
                &names,
                owner,
                &receivers,
            );
            let (true, Some(arguments)) = (ts_is_value_assertion(assertion), arguments) else {
                return false;
            };
            let neutral = arguments
                .get(index)
                .and_then(|argument| numeric_literal_value(argument))
                .is_some_and(|value| value == change.neutral);
            if !neutral {
                return false;
            }
            // A nested owner call (`scaled(1, scaled(3, 4))`) has arguments
            // this reader does not check.
            let calls = ts_owner_calls_in(observed, &names, &receivers);
            if calls != 1 {
                return false;
            }
            accounted += calls;
            seen = true;
        }
        if ts_owner_calls_in(&candidate.test.body_text, &names, &receivers) != accounted
            || ts_owner_mentions_in(
                &ts_mask_literals_and_comments(&candidate.test.body_text),
                &names,
            ) != accounted
        {
            return false;
        }
    }
    seen
}

/// RIPR-SPEC-0248 rule 5: the symbol key of the changed `[key]: value,`
/// property when the owner returns it in a top-level object literal, the
/// module declares `key` as a `Symbol`, and every related assertion that names
/// the owner observes it only as `structuredClone(owner(...))`. `None` keeps
/// the credit for any other shape.
fn ts_clone_hides_symbol_key(context: &TsPostLadderContext<'_>) -> Option<String> {
    let owner = context.owner;
    let key = ts_symbol_key_property(context.line_text)?;
    if ts_symbol_key_property(context.old_line_text?).as_deref() != Some(key.as_str()) {
        return None;
    }
    let lines = owner_source_lines(owner, context.workspace_root)?;
    let changed = context.line.checked_sub(owner.start_line)?;
    if lines.get(changed)?.trim() != context.line_text.trim()
        || !ts_owner_returns_symbol_key(&lines, changed, &key)
        || !ts_value_names_are_owner_bindings(&lines, changed, context.line_text)
        || !ts_value_names_are_owner_bindings(&lines, changed, context.old_line_text?)
    {
        return None;
    }
    let module = super::bounded_read::normalize_crlf(super::decode_source_bytes(
        crate::analysis::committed_source::read_source_bytes(context.workspace_root?, &owner.file)
            .ok()??,
    )?);
    if !ts_module_symbol_const(&module, &key) || ts_module_may_rebind_owner(&module, &owner.name) {
        return None;
    }
    let mut observed_through_clone = false;
    // Per test file: its source, the owner spellings its related tests use
    // and the clone assertions accounted for in it.
    let mut clone_checked_files: Vec<(&PathBuf, String, Vec<&str>, usize)> = Vec::new();
    for candidate in context
        .candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let test = candidate.test;
        if !matches!(
            candidate.relation,
            TypeScriptRelationKind::DirectOwnerCall
                | TypeScriptRelationKind::ImportAliasOwnerCall
                | TypeScriptRelationKind::ImportedOwnerCall
                | TypeScriptRelationKind::ReExportChainFollowed
        ) || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
            || local_identifier_declared_in_test_body(&test.body_text, "structuredClone")
            || test
                .imports_in_file
                .iter()
                .any(|import| import.local == "structuredClone")
            // The owner imported under two spellings (`parse, parse as
            // direct`): the relation names one, and an assertion through the
            // other would go uncounted.
            || test
                .imports_in_file
                .iter()
                .filter(|import| {
                    import.imported.as_deref() == Some(owner.name.as_str())
                        || import.local == owner.name
                })
                .count()
                > 1
        {
            return None;
        }
        // A file-level declaration, a global assignment or a stubbed global
        // can make `structuredClone` keep symbol keys, and a setup hook or
        // file-level code can read the key outside every test body.
        if !clone_checked_files
            .iter()
            .any(|(file, ..)| *file == &test.file)
        {
            let source = super::bounded_read::normalize_crlf(super::decode_source_bytes(
                crate::analysis::committed_source::read_source_bytes(
                    context.workspace_root?,
                    &test.file,
                )
                .ok()??,
            )?);
            if ts_file_may_rebind_structured_clone(&source)
                || ts_file_may_read_symbol_key(&source, &key)
                || ts_file_may_assert_outside_tests(&source)
                || ts_file_may_reach_exports_indirectly(&source)
            {
                return None;
            }
            clone_checked_files.push((&test.file, source, Vec::new(), 0));
        }
        let names =
            ts_owner_call_names(candidate, owner, context.alias_map, context.workspace_root);
        let receivers = unshadowed_owner_namespace_receivers(
            test,
            owner,
            context.alias_map,
            context.workspace_root,
        );
        let mut accounted = 0;
        for assertion in &test.assertions {
            if !ts_assertion_mentions_owner(assertion, &names, &receivers) {
                continue;
            }
            let cloned = assertion
                .observed_expression
                .as_deref()
                .and_then(ts_structured_clone_argument)?;
            ts_whole_owner_call_arguments(cloned, &names, owner, &receivers)?;
            accounted += 1;
        }
        // Every oracle-bearing test must observe the owner through a clone,
        // and no owner call or mention may sit outside such an assertion.
        // Every assertion of the test must be one of those: an assertion on
        // another callee could reach the owner under a spelling the relation
        // does not name (`export { parse as direct }` in another file).
        // The body's own count of `expect`/`assert` words must agree too:
        // an assertion inside a nested callback is not recorded.
        if accounted == 0
            || test.assertions.len() != accounted
            || ts_assertion_entry_words(&test.body_text) != accounted
            || ts_owner_calls_in(&test.body_text, &names, &receivers) != accounted
            || ts_owner_mentions_in(&ts_mask_literals_and_comments(&test.body_text), &names)
                != accounted
        {
            return None;
        }
        let (_, _, file_names, file_accounted) = clone_checked_files
            .iter_mut()
            .find(|(file, ..)| *file == &test.file)?;
        for name in &names {
            if !file_names.contains(name) {
                file_names.push(*name);
            }
        }
        *file_accounted += accounted;
        observed_through_clone = true;
    }
    // Every mention of the owner anywhere in a test file, outside its import
    // lines, must be one of the accounted clone assertions. A file-level
    // `const r = parse(x)`, an alias (`const p = parse`), `m.parse` or a
    // destructured `require` lets another test assert the uncloned result
    // without naming the owner in its own body.
    if clone_checked_files
        .iter()
        .any(|(_, source, names, accounted)| ts_file_owner_mentions(source, names) != *accounted)
    {
        return None;
    }
    observed_through_clone.then_some(key)
}

/// RIPR-SPEC-0248 rule 3: at least one value assertion observes the whole
/// result of an owner call and compares it with another whole owner call
/// (`normalize(normalize(text))` against `normalize(text)`), and every owner
/// call of the related tests sits in such an assertion. Any other assertion
/// naming the owner (a weak matcher included), or an owner call outside the
/// assertions, keeps the credit. A constant return value satisfies the
/// relation, so it cannot notice a changed return value.
fn ts_assertions_only_relate_owner_calls(context: &TsPostLadderContext<'_>) -> bool {
    let owner = context.owner;
    let mut relational = false;
    for candidate in context.candidates {
        if !matches!(
            candidate.relation,
            TypeScriptRelationKind::DirectOwnerCall
                | TypeScriptRelationKind::ImportAliasOwnerCall
                | TypeScriptRelationKind::ImportedOwnerCall
        ) || local_identifier_declared_in_test_body(&candidate.test.body_text, &owner.name)
        {
            return false;
        }
        let names =
            ts_owner_call_names(candidate, owner, context.alias_map, context.workspace_root);
        let receivers = unshadowed_owner_namespace_receivers(
            candidate.test,
            owner,
            context.alias_map,
            context.workspace_root,
        );
        let mut accounted = 0;
        for assertion in &candidate.test.assertions {
            if !ts_assertion_mentions_owner(assertion, &names, &receivers) {
                continue;
            }
            let (Some(observed), Some(expected)) = (
                assertion.observed_expression.as_deref(),
                assertion.dynamic_expected_text.as_deref(),
            ) else {
                return false;
            };
            let observes_call = ts_observed_owner_call_arguments(
                candidate.test,
                assertion,
                &names,
                owner,
                &receivers,
            )
            .is_some();
            let expected_is_owner_call =
                ts_whole_owner_call_arguments(expected, &names, owner, &receivers).is_some();
            let one_hop_binding = ts_one_hop_owner_binding(
                &candidate.test.body_text,
                observed,
                expected,
                &names,
                owner,
                &receivers,
            );
            if !(ts_is_value_assertion(assertion)
                && observes_call
                && (expected_is_owner_call || one_hop_binding.is_some()))
            {
                return false;
            }
            // The expected side is either an owner call or a local bound to
            // one; the binding's call is the one the declaration adds.
            let expected_calls = one_hop_binding.unwrap_or(expected);
            accounted += ts_owner_calls_in(observed, &names, &receivers)
                + ts_owner_calls_in(expected_calls, &names, &receivers);
            relational = true;
        }
        if ts_owner_calls_in(&candidate.test.body_text, &names, &receivers) != accounted
            || ts_owner_mentions_in(
                &ts_mask_literals_and_comments(&candidate.test.body_text),
                &names,
            ) != accounted
        {
            return false;
        }
    }
    relational
}

/// RIPR-SPEC-0248 rule 3, one-hop spelling: the matcher argument `expected`
/// is a plain local bound by exactly one single-line
/// `const local = <whole owner call>;` and named nowhere else in the body
/// except inside `observed`
/// (`const once = normalize(t); expect(normalize(once)).toEqual(once)`).
/// Returns the initializer so the caller accounts for the call it adds. A
/// `let`, a reassignment, a second declaration, a type annotation, a
/// multi-line initializer or any other mention of the local returns `None`,
/// which keeps the credit.
fn ts_one_hop_owner_binding<'a>(
    body_text: &'a str,
    observed: &str,
    expected: &str,
    names: &[&str],
    owner: &TypeScriptOwner,
    receivers: &[String],
) -> Option<&'a str> {
    let local = expected.trim();
    if !is_plain_identifier(local) {
        return None;
    }
    let mentions =
        |text: &str| ts_owner_mentions_in(&ts_mask_literals_and_comments(text), &[local]);
    // The declaration and the matcher argument each name the local once.
    if mentions(body_text) != mentions(observed) + 2 {
        return None;
    }
    let mut initializers = body_text.lines().filter_map(|line| {
        let rest = line.trim().strip_prefix("const ")?.trim_start();
        let rest = rest.strip_prefix(local)?;
        let rest = rest.trim_start().strip_prefix('=')?;
        (!rest.starts_with('=')).then(|| {
            let init = rest.trim();
            init.strip_suffix(';').unwrap_or(init).trim()
        })
    });
    let init = initializers.next()?;
    if initializers.next().is_some() {
        return None;
    }
    ts_whole_owner_call_arguments(init, names, owner, receivers).map(|_| init)
}

/// The names a related test calls the owner by: its own name, plus the
/// `import { owner as local }` locals behind an `ImportAliasOwnerCall`
/// relation and the RIPR-SPEC-0251 default-import locals behind an
/// `ImportedOwnerCall` relation.
pub(crate) fn ts_owner_call_names<'a>(
    candidate: &TypeScriptRelatedCandidate<'a>,
    owner: &'a TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<&'a str> {
    let mut names: Vec<&'a str> = vec![owner.name.as_str()];
    if candidate.relation == TypeScriptRelationKind::ImportAliasOwnerCall {
        names.extend(import_alias_owner_locals(
            candidate.test,
            owner,
            alias_map,
            workspace_root,
        ));
    }
    if candidate.relation == TypeScriptRelationKind::ImportedOwnerCall {
        names.extend(default_import_owner_locals(
            candidate.test,
            owner,
            alias_map,
            workspace_root,
        ));
    }
    names
}

/// The arguments of the owner call whose whole result `assertion` observes,
/// directly or through a local bound once to that call.
pub(crate) fn ts_observed_owner_call_arguments(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    names: &[&str],
    owner: &TypeScriptOwner,
    receivers: &[String],
) -> Option<Vec<String>> {
    ts_observed_owner_call(test, assertion, names, owner, receivers).map(|(args, _)| args)
}

/// Keep the distinction between the call and its awaited value when a
/// primitive expectation can hold only after settlement.
pub(super) fn ts_observed_owner_call(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    names: &[&str],
    owner: &TypeScriptOwner,
    receivers: &[String],
) -> Option<(Vec<String>, CallResult)> {
    let observed = assertion.observed_expression.as_deref()?.trim();
    ts_whole_owner_call_arguments(observed, names, owner, receivers)
        .map(|args| (args, CallResult::unwrapped(observed.starts_with("await "))))
        .or_else(|| {
            names.iter().find_map(|name| {
                ts_observed_local_owner_call_arguments(test, assertion, name, receivers)
            })
        })
}

/// The arguments of the owner call `observed` is, whole: `name(...)` for the
/// owner's name or one of its rename locals, or `ns.owner(...)` through a
/// receiver bound to the owner's module, optionally awaited, with optional
/// space before `(`. `None` for a member or call on the result.
fn ts_whole_owner_call_arguments(
    observed: &str,
    names: &[&str],
    owner: &TypeScriptOwner,
    receivers: &[String],
) -> Option<Vec<String>> {
    let observed = observed.trim();
    let observed = observed
        .strip_prefix("await ")
        .map_or(observed, str::trim_start);
    let qualified = receivers
        .iter()
        .filter_map(|receiver| observed.strip_prefix(receiver.as_str()))
        .filter_map(|rest| rest.trim_start().strip_prefix('.'))
        .filter_map(|rest| rest.trim_start().strip_prefix(owner.name.as_str()));
    let bare = names.iter().filter_map(|name| observed.strip_prefix(name));
    bare.chain(qualified)
        .map(str::trim_start)
        .find(|rest| ts_is_one_argument_list(rest))
        .and_then(|rest| balanced_call_arguments(&rest[1..]))
        .map(positional_prefix)
}

/// RIPR-SPEC-0246 rule 3: the arguments of the owner call (named as
/// `ts_whole_owner_call_arguments` names it) when `observed` is exactly its
/// member `key`: `owner(...).key`, `owner(...)?.key` or `owner(...)["key"]`,
/// with nothing after it. `None` for anything else, including an operator
/// after the member (`.key ?? true` passes on both versions) and an awaited
/// form (`await owner(x).key` awaits the member, not the call).
fn ts_owner_call_member_arguments(
    observed: &str,
    names: &[&str],
    owner: &TypeScriptOwner,
    receivers: &[String],
    key: &str,
) -> Option<Vec<String>> {
    let observed = observed.trim();
    let qualified = receivers
        .iter()
        .filter_map(|receiver| observed.strip_prefix(receiver.as_str()))
        .filter_map(|rest| rest.trim_start().strip_prefix('.'))
        .filter_map(|rest| rest.trim_start().strip_prefix(owner.name.as_str()));
    let bare = names.iter().filter_map(|name| observed.strip_prefix(name));
    for rest in bare.chain(qualified).map(str::trim_start) {
        let Some(arguments) = rest
            .strip_prefix('(')
            .and_then(balanced_call_arguments)
            .map(positional_prefix)
        else {
            continue;
        };
        let Some(end) = call_list_end(rest) else {
            continue;
        };
        let tail = rest[end..].trim_start();
        let optional = tail.strip_prefix("?.").map(str::trim_start);
        let dotted = optional
            .filter(|tail| !tail.starts_with('['))
            .or_else(|| tail.strip_prefix('.').map(str::trim_start))
            .and_then(|tail| tail.strip_prefix(key))
            .is_some_and(|after| after.trim().is_empty());
        let bracketed = optional
            .unwrap_or(tail)
            .strip_prefix('[')
            .map(str::trim_start)
            .and_then(|inner| {
                ['"', '\''].into_iter().find_map(|quote| {
                    inner
                        .strip_prefix(quote)?
                        .strip_prefix(key)?
                        .strip_prefix(quote)
                })
            })
            .and_then(|after| after.trim_start().strip_prefix(']'))
            .is_some_and(|after| after.trim().is_empty());
        if dotted || bracketed {
            return Some(arguments);
        }
    }
    None
}

/// The byte offset just past the `)` that closes the argument list opening
/// `rest`, skipping brackets and quoted text, or `None` when it never closes.
fn call_list_end(rest: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in rest.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (ch == ')').then_some(index + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// RIPR-SPEC-0246 rule 1: the identifier whose returned object the change
/// swaps for a copy of itself, or back. Matches `return x` against
/// `return { ...x }`, `return [...x]`, `return Object.assign({}, x)` or
/// `return structuredClone(x)` in either direction; anything else (an added
/// or overridden field, a different identifier) is `None`.
pub(crate) fn ts_identity_copy_subject(old_line: &str, new_line: &str) -> Option<String> {
    fn returned(line: &str) -> Option<String> {
        let rest = line.trim().strip_prefix("return")?;
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let expr: String = rest
            .trim()
            .trim_end_matches(';')
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        (!expr.is_empty()).then_some(expr)
    }
    fn is_identifier(text: &str) -> bool {
        let mut chars = text.chars();
        chars
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
            && chars.all(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '$')
    }
    fn copied(expr: &str) -> Option<&str> {
        let inner = expr
            .strip_prefix("{...")
            .and_then(|rest| rest.strip_suffix('}'))
            .or_else(|| {
                expr.strip_prefix("[...")
                    .and_then(|rest| rest.strip_suffix(']'))
            })
            .or_else(|| {
                expr.strip_prefix("Object.assign({},")
                    .and_then(|rest| rest.strip_suffix(')'))
            })
            .or_else(|| {
                expr.strip_prefix("structuredClone(")
                    .and_then(|rest| rest.strip_suffix(')'))
            })?;
        is_identifier(inner).then_some(inner)
    }
    let (old, new) = (returned(old_line)?, returned(new_line)?);
    if is_identifier(&old) {
        (copied(&new)? == old).then_some(old)
    } else {
        (is_identifier(&new) && copied(&old)? == new).then_some(new)
    }
}

/// A string literal without its quotes, so `'x'` and `"x"` compare equal.
fn ts_unquoted(text: &str) -> &str {
    ['\'', '"', '`']
        .iter()
        .find_map(|quote| text.strip_prefix(*quote)?.strip_suffix(*quote))
        .unwrap_or(text)
}

/// Two literal texts denote one value. Quotes only drop when both sides are
/// quoted strings, so `11` and `'11'` (number vs string) stay different.
fn ts_same_literal(a: &str, b: &str) -> bool {
    let quoted = |text: &str| ts_unquoted(text).len() != text.len();
    quoted(a) == quoted(b) && ts_unquoted(a) == ts_unquoted(b)
}

/// `true` when an oracle-bearing related test asserts the bare `owner` against
/// exactly `literal` (`expect(LIMIT).toBe(11)`).
fn ts_candidates_expect_literal(
    candidates: &[TypeScriptRelatedCandidate<'_>],
    owner: &str,
    literal: &str,
) -> bool {
    candidates.iter().any(|candidate| {
        candidate.relation.uses_oracle()
            && candidate.test.assertions.iter().any(|assertion| {
                assertion.observed_expression.as_deref().map(str::trim) == Some(owner)
                    && assertion
                        .expected_value_or_variant
                        .as_deref()
                        .is_some_and(|expected| ts_same_literal(expected.trim(), literal))
            })
    })
}

/// `true` when a related test that grants oracle credit pins identity. A
/// heuristic (name-linked) relation cannot see the owner's result, so its
/// `toBe` does not count. Heuristic candidates appear today only when no
/// oracle relation exists, which never reaches `exposed`; the filter keeps
/// rule 1 correct if that ordering changes.
pub(super) fn ts_candidates_pin_identity(
    candidates: &[TypeScriptRelatedCandidate<'_>],
    owner: &str,
) -> bool {
    candidates.iter().any(|candidate| {
        candidate.relation.uses_oracle() && ts_test_pins_identity(candidate.test, owner)
    })
}

/// `true` when a test asserts directly on the owner call's result
/// (`expect(owner(...))`, not a member of it or a local) with a matcher that
/// compares identity for objects. The assertion carries that property:
/// built-in `toBe` / `strictEqual` / AVA `t.is`, and a RIPR-SPEC-0262
/// credited strict custom matcher (`pass: r === e`). Matcher names and
/// `exact_value` are not consulted here: `toEqual` shares that kind and
/// must not pin identity. chai `equal` stays false because the `.deep`
/// flag is not part of the recorded matcher (fail closed).
fn ts_test_pins_identity(test: &TypeScriptTest, owner: &str) -> bool {
    test.assertions.iter().any(|assertion| {
        // A literal expected value (`toBe(null)`, `toBeSame(null)`) pins a
        // branch, never the returned object's identity.
        assertion.compares_reference_identity
            && assertion.has_dynamic_matcher_arg
            && assertion
                .observed_expression
                .as_deref()
                .and_then(|observed| observed.trim().strip_prefix(owner))
                .is_some_and(ts_is_one_argument_list)
    })
}

/// `true` when `rest` is exactly one balanced `(...)`, so the observed
/// expression is the owner call itself and not a member or call on it
/// (`owner(x)["k"]`, `owner(x)?.has(k)`, `owner(x) .name`).
pub(crate) fn ts_is_one_argument_list(rest: &str) -> bool {
    if !rest.starts_with('(') {
        return false;
    }
    // Blank literals first so a `)` inside a string (`owner("(") + f(")")`)
    // cannot balance the count.
    let masked = ts_mask_literals_and_comments(rest);
    let mut depth = 0usize;
    for (index, c) in masked.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return index + 1 == masked.len();
                }
            }
            _ => {}
        }
    }
    false
}

/// The finding-wide ladder facts rule 8 re-reads per test file: the parsed
/// predicate boundary, the per-row activations aligned with the related
/// candidates (#5527), and the rule-4 error-change facts.
#[derive(Clone, Copy)]
struct Rule8LadderFacts<'a> {
    boundary: &'a TsPredicateBoundary,
    activations: &'a [TypeScriptPredicateActivation],
    error_facts: &'a ErrorChangeFacts,
    mock_facts: &'a MockCallFacts,
    pin_facts: &'a PinFacts,
    push_facts: &'a super::push_argument_guard::PushArgumentFacts,
    returned_array_pins: &'a PinFacts,
    old_line_text: Option<&'a str>,
    changed_field: Option<&'a TypeScriptChangedField>,
    changed_fields: &'a [TypeScriptChangedField],
    unchanged_shorthand: Option<&'a str>,
    changed_return: Option<&'a TypeScriptChangedReturnLiteral>,
    key_change: Option<&'a TypeScriptObjectKeyChange>,
    constant_key: Option<&'a super::constant_key_guard::ConstantKeyPath>,
}

/// RIPR-SPEC-0243 rule 8 over the related candidates of an `exposed` ladder
/// result: the changed-line callee every exposing test file mocks.
///
/// A test file exposes the change when its own candidates satisfy ladder
/// rule 4 (oracle-eligible reach not only through a module entry, a
/// family-matched strong assertion, a witnessed predicate boundary and a
/// passing observation guard). When no single file does (the aggregate
/// result combined evidence from several files), any contributing
/// oracle-eligible file that mocks the callee is enough (fail closed).
fn ts_rule8_mocked_changed_callee(
    probe_shape: &TypeScriptProbeShape,
    line_text: &str,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    ladder: Rule8LadderFacts<'_>,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<MockedChangedCallee> {
    let Rule8LadderFacts {
        boundary,
        activations,
        error_facts,
        mock_facts,
        pin_facts,
        push_facts,
        returned_array_pins,
        old_line_text,
        changed_field,
        changed_fields,
        unchanged_shorthand,
        changed_return,
        key_change,
        constant_key,
    } = ladder;
    let mut files: Vec<&Path> = Vec::new();
    for candidate in candidates {
        if !files.contains(&candidate.test.file.as_path()) {
            files.push(candidate.test.file.as_path());
        }
    }
    let mut exposing = Vec::new();
    let mut contributing = Vec::new();
    for file in files {
        let in_file =
            |candidate: &TypeScriptRelatedCandidate<'_>| candidate.test.file.as_path() == file;
        let subset: Vec<TypeScriptRelatedCandidate<'_>> =
            candidates.iter().filter(|c| in_file(c)).copied().collect();
        // The per-row activations (#5527) are aligned with `candidates`.
        let subset_activations: Vec<TypeScriptPredicateActivation> = candidates
            .iter()
            .zip(activations)
            .filter(|(candidate, _)| in_file(candidate))
            .map(|(_, activation)| *activation)
            .collect();
        let Some(representative) = subset
            .iter()
            .find(|candidate| candidate.relation.uses_oracle())
            .copied()
        else {
            continue;
        };
        contributing.push(representative);
        let only_module_entry = subset
            .iter()
            .filter(|candidate| candidate.relation.uses_oracle())
            .all(|candidate| candidate.relation == TypeScriptRelationKind::ModuleEntryCall);
        let (strength, _) = strongest_family_matching_oracle(
            &probe_shape.family,
            OwnerImportScope {
                owner,
                alias_map,
                workspace_root,
            },
            &subset,
            error_facts,
            mock_facts,
            pin_facts,
            push_facts,
        );
        if !only_module_entry
            && strength >= OracleStrength::Strong.rank()
            && ts_predicate_boundary_witnessed_by_rows(boundary, &subset_activations)
            && ts_changed_value_is_observed(
                probe_shape,
                line_text,
                owner,
                &subset,
                alias_map,
                workspace_root,
                CreditFacts {
                    mock_facts,
                    pin_facts,
                    push_facts,
                    returned_array_pins,
                    old_line_text,
                    changed_field,
                    changed_fields,
                    unchanged_shorthand,
                    changed_return,
                    key_change,
                    constant_key,
                },
            )
        {
            exposing.push(representative);
        }
    }
    if exposing.is_empty() {
        return contributing.into_iter().find_map(|test| {
            changed_line_callee_mocked_by_every_file(
                line_text,
                owner,
                &[test],
                alias_map,
                workspace_root,
            )
        });
    }
    changed_line_callee_mocked_by_every_file(line_text, owner, &exposing, alias_map, workspace_root)
}

fn observed_evidence_label(related: &[RelatedTest]) -> &'static str {
    if related.iter().any(|test| {
        test.oracle
            .as_deref()
            .is_some_and(|oracle| oracle.starts_with("t."))
    }) {
        "related TypeScript `t.*` evidence"
    } else {
        "related Jest/Vitest evidence"
    }
}

/// Describe the missing static relation without inferring that no test exists.
/// The ordinary-owner fallback has no specific import-resolution failure cause.
/// Disclosure for an owner whose callers in other modules were not followed
/// because more than `MAX_CROSS_MODULE_ENTRIES` of them call it (#13592,
/// RIPR-SPEC-0243).
pub(crate) fn cross_module_fan_in_limit_missing(owner: &TypeScriptOwner) -> String {
    let uses = if owner.owner_kind == OwnerKind::ModuleFunction {
        "read"
    } else {
        "call"
    };
    format!(
        "More than {MAX_CROSS_MODULE_ENTRIES} exported functions of other modules import and {uses} `{}`, past the limit ripr follows, so reach through one of them was not checked.",
        owner.name
    )
}

pub(crate) fn computed_module_load_missing(
    owner: &TypeScriptOwner,
    test_file: &Path,
    line: usize,
    module: &Path,
) -> String {
    format!(
        "`{}` loads modules by a computed path (line {line}), and `{}`, which it may load, imports `{}`; whether that test reaches the change is not established either way.",
        test_file.display().to_string().replace('\\', "/"),
        module.display().to_string().replace('\\', "/"),
        owner.class_name.as_deref().unwrap_or(&owner.name)
    )
}

/// Why an owner no test calls by name may still be tested (#21293).
fn caller_reach_missing(
    owner: &TypeScriptOwner,
    reach: &super::caller_reach::CallerReach,
) -> String {
    let test = normalized_path(&reach.test_file);
    let called = match &owner.class_name {
        Some(class) if owner.name == "constructor" => format!("new {class}"),
        Some(class) => format!("{class}.{}", owner.name),
        None => owner.name.clone(),
    };
    if reach.setup {
        return format!(
            "`{test}` calls `{called}` for the whole file, outside any test. ripr cannot tell whether one of its tests would notice this change.",
        );
    }
    // `utils.toJSONObject(..)` through an object the owner is a member of.
    if reach.caller.rsplit('.').next() == Some(owner.name.as_str()) {
        return format!(
            "`{test}` uses `{}` through an object ripr does not follow. ripr cannot tell whether that test would notice this change.",
            owner.name,
        );
    }
    let caller = match reach.caller.strip_prefix("the default export of ") {
        Some(module) => format!("the default export of `{module}`"),
        None => format!("`{}`", reach.caller),
    };
    format!(
        "No test calls `{called}` directly, but `{test}` uses {caller}, whose code leads to it. ripr cannot tell whether that test would notice this change.",
    )
}

/// Disclosure for an owner whose package declares a test runner ripr does not
/// recognise (#16962, RIPR-SPEC-0243).
pub(crate) fn unrecognized_runner_missing(owner: &TypeScriptOwner, runner: &str) -> String {
    format!(
        "This package's tests run under `{runner}`, which ripr does not recognise (ripr reads test registrations for Jest, Vitest, Bun, Mocha, Ava and `node --test`), so whether a test reaches `{}` is not established either way; run the suite or inspect its test files by hand.",
        owner.name
    )
}

/// The skipped call as finding text names it: `test/a.test.ts:6`.
fn skipped_call_place(call: &super::skipped_calls::SkippedCall) -> String {
    format!(
        "{}:{}",
        call.test_file.display().to_string().replace('\\', "/"),
        call.line
    )
}

fn skipped_call_missing(
    owner: &TypeScriptOwner,
    call: &super::skipped_calls::SkippedCall,
) -> String {
    format!(
        "`{}` calls `{}`, but in a skipped test. No statically linked test that runs was established.",
        skipped_call_place(call),
        owner.name
    )
}

fn skipped_call_recommendation(
    owner: &TypeScriptOwner,
    call: &super::skipped_calls::SkippedCall,
) -> String {
    format!(
        "TypeScript preview advisory: the call of `{}` at `{}` is in a skipped test, which gives no evidence. Enable that test, or add one that runs and asserts the changed behavior. Then run the project's native test command and rerun `ripr check` to refresh the finding.",
        owner.name,
        skipped_call_place(call)
    )
}

pub(crate) fn no_static_path_missing(owner: &TypeScriptOwner) -> String {
    if matches!(
        owner.method_kind,
        TypeScriptMethodKind::ReplacedInConstructor | TypeScriptMethodKind::ReplacedByAssignment
    ) {
        let assignment = if owner.method_kind == TypeScriptMethodKind::ReplacedInConstructor {
            format!("`this.{} = ...` in the constructor", owner.name)
        } else {
            format!("`{}.{} = ...`", replaced_member_target(owner), owner.name)
        };
        return format!(
            "An assignment in this file ({assignment}) replaces this body, so a call of `{}` runs the assigned value, not the changed code (RIPR-SPEC-0243 rule 29).",
            owner.name
        );
    }
    if owner.method_kind == TypeScriptMethodKind::PrototypeWritten {
        return format!(
            "This file writes to a prototype in a form ripr does not follow to one member (`Object.assign(Class.prototype, ...)`, a computed key, `Object.getPrototypeOf(...)`, or an alias of a prototype), so a call of `{}` may run a written value, not the changed code.",
            owner.name
        );
    }
    if owner.method_kind == TypeScriptMethodKind::FieldShadowed {
        return format!(
            "A field of the same class is also named `{}` and shadows this body, so a call of `{}` runs the field's value, not the changed code (RIPR-SPEC-0243 rule 28).",
            owner.name, owner.name
        );
    }
    if owner.method_kind == TypeScriptMethodKind::Overwritten {
        return format!(
            "A later member of the same class defines `{}` again and replaces this body, so no call runs the changed code (RIPR-SPEC-0243 rule 26).",
            owner.name
        );
    }
    match owner.owner_kind {
        OwnerKind::Method => format!(
            "No trusted TypeScript method receiver relation for `{}`. Direct `new ClassName(...)` receiver calls are supported, but factories, dependency injection, mocked modules, prototype aliases, and dynamic property access stay ambiguous in preview.",
            owner.name
        ),
        OwnerKind::ClassMethod => format!(
            "No trusted TypeScript class-method relation for `{}`. Direct same-file or imported `Class.method(...)` calls are supported, but local shadows, mocked modules, namespace chains, dynamic member access, and missing class-name context stay ambiguous in preview.",
            owner.name
        ),
        OwnerKind::ModuleFunction if owner.constructor_callback => format!(
            "No statically linked test builds and exercises `{}`. The changed code may sit inside a function passed to the call that initializes it; such code may run only when a value built from `{}` is used rather than as a module-level constant, which a constant observer such as `expect(IMPORTED_CONST)` cannot observe.",
            owner.name, owner.name
        ),
        OwnerKind::ModuleFunction => format!(
            "No trusted TypeScript module-initializer observer for `{}`. Direct `expect(IMPORTED_CONST)...` and `expect(namespace.EXPORT)...` observers are supported, but helper-derived values, shadowed aliases, dynamic initialization, and non-expect references stay advisory in preview.",
            owner.name
        ),
        _ => format!(
            "No statically linked test call to {} was established; inspect existing test calls and their import/export paths.",
            called_owner(owner)
        ),
    }
}

/// How a test's call names `owner`: `` `name(` ``. An unnamed default export
/// has no name of its own, and a test imports it under any name, so there is
/// no `default(` call to look for (#20570).
fn called_owner(owner: &TypeScriptOwner) -> String {
    if owner.name == "default" {
        format!(
            "the default export of `{}`",
            crate::analysis::stable_display_path_text(&owner.file)
        )
    } else {
        format!("`{}(`", owner.name)
    }
}

/// `Class.prototype` (instance) or `Class` (static), the receiver a top-level
/// assignment replacing `owner` writes to.
fn replaced_member_target(owner: &TypeScriptOwner) -> String {
    let class_name = owner.class_name.as_deref().unwrap_or("Class");
    if owner.owner_kind == OwnerKind::ClassMethod {
        class_name.to_string()
    } else {
        format!("{class_name}.prototype")
    }
}

/// Most exported entry names a next step lists.
const MAX_LISTED_ENTRY_NAMES: usize = 3;

/// The exported names (of the owner's module or a module importing it) a
/// test can call to reach it (`module_entries`), backticked and comma-joined,
/// at most
/// [`MAX_LISTED_ENTRY_NAMES`] with a count of the rest. Class members,
/// decorated methods and instance factories are reached through a receiver
/// or a getter read, not by calling the name, so they are left out. Empty
/// when there is none.
fn exported_entry_names(owner: &TypeScriptOwner) -> String {
    let names: std::collections::BTreeSet<&str> = owner
        .module_entries
        .iter()
        .filter(|entry| {
            entry.class_member.is_none() && entry.decorated.is_none() && !entry.instance_factory
        })
        .map(|entry| entry.name.as_str())
        .collect();
    let mut listed: Vec<String> = names
        .iter()
        .take(MAX_LISTED_ENTRY_NAMES)
        .map(|name| format!("`{name}`"))
        .collect();
    if names.len() > MAX_LISTED_ENTRY_NAMES {
        listed.push(format!("{} more", names.len() - MAX_LISTED_ENTRY_NAMES));
    }
    listed.join(", ")
}

pub(crate) fn no_static_path_recommendation(owner: &TypeScriptOwner) -> String {
    use crate::domain::TYPESCRIPT_INSPECT_CALLS_STEP;
    if matches!(
        owner.method_kind,
        TypeScriptMethodKind::ReplacedInConstructor | TypeScriptMethodKind::ReplacedByAssignment
    ) {
        // #16314: a direct receiver call runs the assigned value, so the
        // usual "add a direct call" advice would point at code that never
        // runs.
        // The example keeps the method through the receiver the assignment
        // writes to.
        let keep = if owner.method_kind == TypeScriptMethodKind::ReplacedInConstructor {
            format!(
                "bind the method itself (`this.{0} = this.{0}.bind(this)`)",
                owner.name
            )
        } else {
            let target = replaced_member_target(owner);
            format!(
                "call the method from the new value (`{target}.{0} = wrap({target}.{0})`)",
                owner.name
            )
        };
        return format!(
            "TypeScript preview advisory: an assignment to `{0}` in this file replaces the method, so a test calling `{0}` runs the assigned value, not the changed body. Remove the assignment, {keep}, or make the change in the assigned function, then rerun `ripr check`.",
            owner.name
        );
    }
    if owner.method_kind == TypeScriptMethodKind::PrototypeWritten {
        // #19460: ripr cannot tell which body a direct receiver call runs,
        // so the usual "add a direct call" advice would not settle it.
        return format!(
            "TypeScript preview advisory: this file writes to a prototype in a form ripr does not follow to one member, so it cannot tell whether a test calling `{0}` runs the changed body. Keep the member's one definition in the class body, or make the change in the value the file writes, then rerun `ripr check`.",
            owner.name
        );
    }
    if owner.method_kind == TypeScriptMethodKind::FieldShadowed {
        // #16306: a direct receiver call reaches the field, so the usual
        // "add a direct call" advice would point at code that never runs.
        return format!(
            "TypeScript preview advisory: the field `{}` of this class shadows the method, so a test calling `{}` runs the field's value, not the changed body. Rename or remove the field or the method, then rerun `ripr check`.",
            owner.name, owner.name
        );
    }
    if owner.method_kind == TypeScriptMethodKind::Overwritten {
        // #16261: a direct receiver call runs the replacement, so the usual
        // "add a direct call" advice would point at the wrong body.
        return format!(
            "TypeScript preview advisory: a later definition of `{}` in the same class replaces this one, so a test calling `{}` runs the later body, not the changed one. Remove or rename the earlier definition, or make the change in the definition that remains, then rerun `ripr check`.",
            owner.name, owner.name
        );
    }
    match owner.owner_kind {
        OwnerKind::Method => {
            "TypeScript preview advisory: method receiver relation is missing context; use a direct `new ClassName(...)` receiver observer when safe, and keep factories, dependency injection, mocked modules, prototype aliases, and dynamic property access advisory.".to_string()
        }
        OwnerKind::ClassMethod => {
            "TypeScript preview advisory: class-method relation is missing context; use a direct same-file or imported `Class.method(...)` observer when safe, and keep local shadows, mocked modules, namespace chains, dynamic member access, and missing class-name context advisory.".to_string()
        }
        OwnerKind::ModuleFunction if owner.constructor_callback => {
            format!(
                "TypeScript preview advisory: the changed code may run only when a value built from `{}` is used, not at module load; if so, call it through a test that builds a value from `{}` and exercises it (for a schema, parse a value), then assert the result. Keep the finding advisory until a test reaches it.",
                owner.name, owner.name
            )
        }
        OwnerKind::ModuleFunction => {
            "TypeScript preview advisory: module initializer observer is missing context; add a direct `expect(IMPORTED_CONST).toBe(...)` or `expect(namespace.EXPORT).toEqual(...)` observer when safe, and keep helper-derived or dynamic initialization evidence advisory.".to_string()
        }
        _ => {
            // #10708: NoStaticPath establishes no statically linked test
            // call, not the universal absence of a test, so the wording
            // first asks for inspection of existing calls and imports. Add
            // a relevant test only if needed, then verify and refresh.
            // No exact test file or verify command is named: neither is
            // evidenced for an owner with no static link. Repair readiness
            // stays suppressed on the finding itself.
            // #6655: an owner other exports of its module reach may be
            // module-private, so the call to add goes through those exports.
            let entries = exported_entry_names(owner);
            if !entries.is_empty() {
                return format!(
                    "TypeScript preview advisory: no statically linked test calls {} or the exports that reach it ({}); {TYPESCRIPT_INSPECT_CALLS_STEP}; if no suitable test exists, add a test that calls one of those exports and asserts the changed behavior with `toBe` / `toEqual`. Then run the project's native test command and rerun `ripr check` to refresh the finding.",
                    called_owner(owner),
                    entries
                );
            }
            format!(
                "TypeScript preview advisory: no statically linked test calls {}; {TYPESCRIPT_INSPECT_CALLS_STEP}; if no suitable test exists, add a test that calls the changed owner and asserts the changed behavior with `toBe` / `toEqual`. Then run the project's native test command and rerun `ripr check` to refresh the finding.",
                called_owner(owner)
            )
        }
    }
}

/// Whether an assertion of a module-entry test observes something computed
/// (the caller has already established a strong oracle): a literal-only value (`expect(1).toBe(1)`) is
/// no oracle for the entry, however exact its matcher. An assertion on any
/// other expression keeps the unknown reading, because the entry may run
/// behind a default import, a factory product or a mock.
fn ts_entry_result_is_asserted(candidates: &[TypeScriptRelatedCandidate<'_>]) -> bool {
    candidates
        .iter()
        .filter(|candidate| candidate.relation == TypeScriptRelationKind::ModuleEntryCall)
        .flat_map(|candidate| candidate.test.assertions.iter())
        .any(|assertion| {
            assertion
                .observed_expression
                .as_deref()
                .is_some_and(|observed| {
                    ts_mask_literals_and_comments(observed)
                        .chars()
                        .any(|ch| ch.is_alphabetic() || ch == '_' || ch == '$')
                })
        })
}

/// Missing-evidence line for an owner reached only through same-module
/// entries: names the entries the related tests call.
/// An entry is named when a related test passes the same relation gate for
/// it, so a default or renamed import names the export it binds.
fn module_entry_reach_summary(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    discriminator_unknown: bool,
    unmentioned_members: &[String],
) -> String {
    // Each candidate's reached entries were recorded when it was related
    // (#13592), so naming them costs no further relation scan.
    let mut called_entries: Vec<&TypeScriptModuleEntry> = candidates
        .iter()
        .filter(|candidate| candidate.relation == TypeScriptRelationKind::ModuleEntryCall)
        .flat_map(|candidate| {
            candidate_reached_entries(candidate, owner, reexport_index, alias_map, workspace_root)
        })
        .filter(|entry| !entry.instance_factory)
        .collect();
    called_entries.sort();
    called_entries.dedup();
    let called: Vec<String> = called_entries
        .iter()
        .map(|entry| module_entry_summary_name(entry, workspace_root))
        .collect();
    // Two default-export entries of one file print the same phrase; keep
    // one. Named entries are left as they are.
    let mut called = called;
    let mut seen_defaults: Vec<String> = Vec::new();
    called.retain(|name| {
        if name.starts_with('`') {
            return true;
        }
        if seen_defaults.contains(name) {
            return false;
        }
        seen_defaults.push(name.clone());
        true
    });
    let entries = if called.is_empty() {
        "an exported caller".to_string()
    } else {
        called.join(", ")
    };
    let cross_module_called = called_entries
        .iter()
        .filter(|entry| entry.cross_module.is_some())
        .count();
    let closure_called = called_entries.iter().any(|entry| entry.closure);
    let opaque_only = called_entries
        .iter()
        .all(|entry| entry.closure || entry.cross_module.is_some());
    let scope = if owner.class_name.is_some() {
        "same-class"
    } else if closure_called && opaque_only {
        // #13592: every path passes the owner, or a function on the way to
        // it, as a value, or crosses a module.
        "callback or value-passing"
    } else if closure_called {
        // Some tests reach it through plain same-module calls too.
        "same-module or callback"
    } else if cross_module_called > 0 && cross_module_called == called_entries.len() {
        // #13592: every entry the tests call is an export of another module
        // that reaches the owner through an imported binding.
        "cross-module"
    } else if cross_module_called > 0 {
        // Some tests reach it through a same-module caller, others through
        // another module's export.
        "same-module or cross-module"
    } else {
        "same-module"
    };
    let member_hint = ts_unmentioned_member_sentence(unmentioned_members, &owner.name, &entries)
        .unwrap_or_default();
    // #17562: a call chain longer than the plain-call bound is disclosed.
    let deep_called = called_entries
        .iter()
        .filter(|entry| entry.beyond_call_bound())
        .count();
    let max_hops = super::module_entries::MODULE_ENTRY_MAX_HOPS;
    let (callers, entries) = if deep_called > 0 && deep_called == called_entries.len() {
        (format!("callers more than {max_hops} calls away"), entries)
    } else if deep_called > 0 {
        (
            "callers".to_string(),
            format!("{entries}; some more than {max_hops} calls away"),
        )
    } else {
        ("callers".to_string(), entries)
    };
    if discriminator_unknown {
        return format!(
            "Related tests reach `{}` only through {scope} {callers} ({}); static evidence cannot confirm whether the changed behavior reaches their assertions, so whether a test checks the changed behavior is not established either way.{member_hint}",
            owner.name, entries
        );
    }
    format!(
        "Related tests reach `{}` only through {scope} {callers} ({}); static evidence cannot confirm the changed behavior reaches their assertions. Add a test whose exact-value assertion depends on the changed behavior of `{}`.{member_hint}",
        owner.name, entries, owner.name
    )
}

/// Whether the related tests check the error only by its message, with
/// `toThrow("...")`, and each such call, read as a call of the owner, runs the
/// changed `throw`. A second check must also fit into each of these tests. A
/// bare `toThrow()` names nothing and is passed over; any other form refuses.
fn message_checks_run_throw(
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: &std::collections::HashMap<PathBuf, String>,
    throw: &super::throw_reach::ChangedThrow<'_>,
) -> bool {
    let mut checks = candidates
        .iter()
        .flat_map(|candidate| {
            let test = candidate.test;
            test.assertions.iter().map(move |check| (test, check))
        })
        .filter(|(_, check)| {
            ts_oracle_kind_matches_seam(&check.oracle_kind, &ProbeFamily::ErrorPath)
                && !(check.error_payload.is_none()
                    && !check.has_dynamic_matcher_arg
                    && matches!(check.matcher.as_str(), "toThrow" | "toThrowError"))
        })
        .peekable();
    checks.peek().is_some()
        && checks.all(|(test, check)| {
            check.error_payload.as_ref().is_some_and(|payload| {
                matches!(
                    payload.kind,
                    TypeScriptErrorPayloadKind::ThrowsLiteral
                        | TypeScriptErrorPayloadKind::RejectsThrowLiteral
                )
            }) && check
                .observed_expression
                .as_deref()
                .zip(sources.get(&test.file))
                .is_some_and(|(call, source)| {
                    super::throw_reach::takes_a_second_check(test, check, source)
                        && throw.runs_in(call, test, source)
                })
        })
}

/// How the reach summary names one entry. An entry exported as default
/// carries only the name `default`, whatever the function is called in its
/// file, and two of them in one sentence cannot be told apart (#18993), so
/// it is named by the file that exports it. A member a test calls on an
/// imported receiver (a static method named `default`) or a CommonJS
/// property named `default` is not the file's default export and keeps its
/// name.
fn module_entry_summary_name(
    entry: &TypeScriptModuleEntry,
    workspace_root: Option<&Path>,
) -> String {
    let unnamed_default = entry.name == "default"
        && entry.exported_as_default
        && entry
            .cross_module
            .as_ref()
            .is_none_or(|link| link.receiver.is_none())
        && entry.exported_class.is_none()
        && entry.object_property.is_none()
        && entry.class_member.is_none()
        && entry.decorated.is_none();
    if !unnamed_default {
        return format!("`{}`", entry.display_name());
    }
    match entry.cross_module.as_ref() {
        Some(link) => {
            let file = workspace_root
                .and_then(|root| link.file.strip_prefix(root).ok())
                .unwrap_or(link.file.as_path());
            format!(
                "the default export of `{}`",
                file.to_string_lossy().replace('\\', "/")
            )
        }
        None => "the module's default export".to_string(),
    }
}

fn related_candidates_error_payload_callback_mismatch(
    candidates: &[TypeScriptRelatedCandidate<'_>],
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    candidates.iter().any(|candidate| {
        if !candidate_observes_owner_call(candidate) {
            return false;
        }
        let owner_aliases =
            if matches!(owner.owner_kind, OwnerKind::Method | OwnerKind::ClassMethod) {
                Vec::new()
            } else {
                import_alias_owner_locals(candidate.test, owner, alias_map, workspace_root)
            };
        super::error_payload_guard::test_error_payload_callback_mismatch_owner(
            candidate.test,
            &owner.name,
            &owner_aliases,
        )
    })
}
