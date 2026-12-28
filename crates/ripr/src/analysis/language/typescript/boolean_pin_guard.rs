//! RIPR-SPEC-0247 rule 5: a truthiness assertion on a call to an owner
//! declared to return `boolean` pins the call's value.
//!
//! `assert.ok(isAdult(18))` and `expect(isAdult(17)).toBeFalsy()` read
//! `smoke_only` because truthiness also accepts `1`, `"x"` and `{}`. A
//! `boolean` owner returns only `true` or `false`, so the same assertion
//! fails for exactly the other value. The same holds for the negated answer
//! compared with a fixed boolean, `expect(!isAdult(17)).toBe(true)`, which
//! RIPR-SPEC-0243 rule 9b reads as smoke for a value of unknown type (#21991).
//!
//! Such an assertion is read as the plain check it is equal to
//! (`expect(isAdult(17)).toBe(false)`), in a per-change copy of the test made
//! before any rule asks. Every rule that grants or withdraws credit then judges
//! it as it judges the plain check.

use super::*;

/// Matchers that assert only the truthiness of the observed value, and the
/// answer they ask for.
const TRUTHINESS_MATCHERS: [(&str, bool); 4] = [
    ("ok", true),
    ("notOk", false),
    ("toBeTruthy", true),
    ("toBeFalsy", false),
];

/// Matchers that compare the observed value with a written `true` or `false`.
const EQUALITY_MATCHERS: [&str; 8] = [
    "toBe",
    "toEqual",
    "toStrictEqual",
    "equal",
    "strictEqual",
    "deepEqual",
    "deepStrictEqual",
    "is",
];

/// `true` when the owner source declares its return type as exactly
/// `boolean` (same shape rules as the `number` annotation reader).
pub(crate) fn ts_owner_declares_boolean_return(owner_source: &str) -> bool {
    ts_owner_declared_return_type(owner_source).is_some_and(|annotation| annotation == "boolean")
}

/// The answer an assertion asks of its observed expression. `None` for one
/// that says something else.
fn asked_answer(assertion: &TypeScriptAssertion) -> Option<bool> {
    if !matches!(
        assertion.oracle_kind,
        OracleKind::SmokeOnly | OracleKind::ExactValue
    ) || assertion.error_payload.is_some()
    {
        return None;
    }
    let matcher = assertion.matcher.as_str();
    if let Some((_, answer)) = TRUTHINESS_MATCHERS
        .iter()
        .find(|(name, _)| *name == matcher)
    {
        // `expect(f(1)).not.toBeTruthy()`, chai's `expect(f(1)).to.not.be.ok`.
        let turned = assertion
            .rendered_call
            .as_deref()
            .is_some_and(|call| call.contains(".not."));
        return Some(*answer != turned);
    }
    if !EQUALITY_MATCHERS.contains(&matcher) {
        return None;
    }
    match assertion.expected_value_or_variant.as_deref()?.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Per-change copies of the related tests in which each assertion on the
/// answer of a `boolean` owner, called with scalar literals only, stands as
/// the plain check it is equal to. Each comes with its position in
/// `candidates`; empty when there is no such assertion.
pub(crate) fn ts_boolean_answer_readings(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: Option<&std::collections::HashMap<PathBuf, String>>,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<(usize, TypeScriptTest)> {
    let mut readings = Vec::new();
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) || !owner
        .source_text
        .as_deref()
        .is_some_and(ts_owner_declares_boolean_return)
    {
        return readings;
    }
    for (index, candidate) in candidates.iter().enumerate() {
        let test = candidate.test;
        if !candidate.relation.uses_oracle()
            || !test.assertions.iter().any(|a| asked_answer(a).is_some())
            || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        {
            continue;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        // A bare `f(...)` is the owner only when this file imports `f` by
        // name from the owner's module.
        let bare_is_owner = test.imports_in_file.iter().any(|import| {
            !import.namespace
                && import.local == owner.name
                && import.imported.as_deref() == Some(owner.name.as_str())
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
        });
        let aliases = import_alias_owner_locals(test, owner, alias_map, workspace_root);
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        let plain = |assertion: &TypeScriptAssertion| {
            let answer = asked_answer(assertion)?;
            let source = sources.and_then(|sources| sources.get(&test.file));
            let mut plain = without_negations(assertion, answer)?;
            // Plain already, unless a local holds the negated call.
            let is_plain = matches!(assertion.oracle_kind, OracleKind::ExactValue);
            if let Some((held, start)) = held_negation(test, &plain, source.map(String::as_str)) {
                plain.observed_expression = Some(held);
                plain.observed_start = Some(start);
                let answer = plain.expected_value_or_variant.as_deref() == Some("true");
                plain = without_negations(&plain, answer)?;
            } else if is_plain {
                return None;
            }
            let literal_arguments =
                ts_observed_owner_call_arguments(test, &plain, &names, owner, &receivers)?
                    .iter()
                    .all(|argument| is_scalar_literal(argument.trim()));
            (literal_arguments
                && observes_imported_owner_result(
                    test,
                    &plain,
                    owner,
                    &receivers,
                    bare_is_owner,
                    &aliases,
                ))
            .then_some(plain)
        };
        let read: Vec<_> = test.assertions.iter().map(plain).collect();
        if read.iter().all(Option::is_none) {
            continue;
        }
        let mut copy = test.clone();
        for (assertion, plain) in copy.assertions.iter_mut().zip(read) {
            if let Some(plain) = plain {
                *assertion = plain;
            }
        }
        readings.push((index, copy));
    }
    readings
}

/// `assertion`, which asks its observed expression for `answer`, as an exact
/// check of the expression below its `!` operators. The rendered call stays the
/// one the test writes.
fn without_negations(assertion: &TypeScriptAssertion, answer: bool) -> Option<TypeScriptAssertion> {
    let observed = assertion.observed_expression.as_deref()?;
    let value = strip_negations(observed);
    let skipped = observed.trim_end().len() - value.len();
    let removed = observed.get(..skipped)?;
    let expected = answer ^ (removed.matches('!').count() % 2 == 1);
    let mut plain = assertion.clone();
    plain
        .rendered_call
        .get_or_insert_with(|| assertion_oracle_text(assertion));
    // The exact matcher of the library the test uses.
    let is_expect = assertion.matcher.starts_with("to");
    plain.matcher = if is_expect { "toBe" } else { "strictEqual" }.to_string();
    plain.argument_count = 1;
    plain.oracle_kind = OracleKind::ExactValue;
    plain.oracle_strength = OracleStrength::Strong;
    plain.oracle_confidence = OracleConfidence::High;
    plain.observed_expression = Some(value.to_string());
    plain.observed_start = match assertion.observed_start {
        Some(start) => Some(start + u32::try_from(skipped).ok()?),
        None => None,
    };
    plain.expected_value_or_variant = Some(expected.to_string());
    plain.has_dynamic_matcher_arg = false;
    plain.dynamic_expected_text = None;
    Some(plain)
}

/// The negated initializer of the local `assertion` reads, and where it starts
/// in the file: `!isAdult(17)` of `const minor = !isAdult(17)`. Only for a
/// local that nothing but this assertion reads: the check then says what it
/// would say with the initializer in its place.
fn held_negation(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    source: Option<&str>,
) -> Option<(String, u32)> {
    let name = assertion.observed_expression.as_deref()?;
    let held = observed_local_initializer(test, assertion)?;
    let text = held.text.trim();
    if !text.starts_with('!') {
        return None;
    }
    let source = source?;
    let body = test.body_text.as_str();
    let above: usize = source
        .split_inclusive('\n')
        .take(test.line.checked_sub(1)?)
        .map(str::len)
        .sum();
    let body_start = above + source.get(above..)?.find(body)?;
    let mut uses = identifier_positions(body, name);
    let (declared, _) = (uses.next()?, uses.next()?);
    if uses.next().is_some() {
        return None;
    }
    let start = body_start + declared + body.get(declared..)?.find(text)?;
    Some((text.to_string(), u32::try_from(start).ok()?))
}

/// Where `name` stands as a whole word in `text`, strings and comments
/// included.
fn identifier_positions<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    let is_word = |c: char| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$');
    text.match_indices(name)
        .map(|(at, _)| at)
        .filter(move |&at| {
            !text[..at].ends_with(is_word) && !text[at + name.len()..].starts_with(is_word)
        })
}

/// `text` without leading `!` operators (`!isAdult(17)`, `!!isAdult(17)`).
fn strip_negations(text: &str) -> &str {
    let mut text = text.trim();
    while let Some(rest) = text.strip_prefix('!') {
        text = rest.trim_start();
    }
    text
}
