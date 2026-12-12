//! RIPR-SPEC-0247 rule 2, type-change amendment (#17991): a loose `==`
//! literal pin reads exact only for a change that keeps the value's type.
//!
//! `assert.equal(port(env), 8080)` passes for `8080` and for `"8080"`, and
//! `assert.equal(first(names), "ann")` passes for `"ann"` and for `["ann"]`.
//! An edit that drops a `parseInt` or swaps an element for a slice changes
//! the value's type and leaves both assertions passing, so the literal does
//! not tell the two versions apart. The pin keeps its `exact_value` / strong
//! reading only when
//!
//! - the owner declares a return type that is the literal's type and the
//!   assertion observes the whole result of one owner call, or
//! - the change is a one-for-one line replacement whose old and new lines
//!   differ only inside string literals, only in number literals, or only
//!   in one arithmetic or comparison operator swapped for another, which
//!   leaves the type of every expression on the line as it was, or
//! - the literal is a number and the assertion reads a count that is always
//!   a number (`x.length`, `x.size`, a mock's call count).
//!
//! Otherwise the assertion reads `relational_check` / weak for this change.

use super::*;

/// Operators whose result is a number whichever of them is written. `+` is
/// left out: it also concatenates strings.
const ARITHMETIC_OPERATORS: [&str; 5] = ["-", "*", "/", "%", "**"];

/// Operators whose result is a boolean whichever of them is written.
const COMPARISON_OPERATORS: [&str; 8] = ["<", "<=", ">", ">=", "==", "!=", "===", "!=="];

/// Per-change copies of the related tests whose loose literal pins this
/// change may defeat, each with its position in `candidates`. The copies
/// read those assertions `relational_check` / weak. Empty when no related
/// test holds such a pin or the change keeps the value's type.
pub(crate) fn ts_loose_literal_demotions(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    line_text: &str,
    old_line_text: Option<&str>,
    single_line_replacement: bool,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<(usize, TypeScriptTest)> {
    if !candidates.iter().any(|candidate| {
        candidate
            .test
            .assertions
            .iter()
            .any(|a| a.loose_literal_pin)
    }) {
        return Vec::new();
    }
    // A per-line old counterpart alone cannot rule out other changed lines
    // of the owner, so the line comparison needs the one-for-one replacement
    // the diff driver established.
    if single_line_replacement
        && old_line_text.is_some_and(|old| ts_edit_keeps_value_types(old, line_text))
    {
        return Vec::new();
    }
    let declared = matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    )
    .then(|| {
        owner
            .source_text
            .as_deref()
            .and_then(ts_owner_declared_return_type)
    })
    .flatten();
    let mut demoted = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let pinned = |assertion: &TypeScriptAssertion| {
            assertion.loose_literal_pin && matches!(assertion.oracle_kind, OracleKind::ExactValue)
        };
        if !candidate.test.assertions.iter().any(pinned) {
            continue;
        }
        let view = declared
            .as_deref()
            .and_then(|_| ImportedOwnerView::read(candidate, owner, alias_map, workspace_root));
        let keeps = |assertion: &TypeScriptAssertion| {
            if observes_a_count(assertion) {
                return true;
            }
            declared.as_deref().is_some_and(|declared| {
                literal_type(assertion.expected_value_or_variant.as_deref()) == Some(declared)
            }) && view
                .as_ref()
                .is_some_and(|view| view.observes_whole_result(assertion, owner))
        };
        if candidate
            .test
            .assertions
            .iter()
            .all(|assertion| !pinned(assertion) || keeps(assertion))
        {
            continue;
        }
        let mut test = candidate.test.clone();
        for (copy, original) in test.assertions.iter_mut().zip(&candidate.test.assertions) {
            if pinned(original) && !keeps(original) {
                copy.oracle_kind = OracleKind::RelationalCheck;
                copy.oracle_strength = OracleStrength::Weak;
                copy.oracle_confidence = derive_oracle_confidence(
                    &copy.oracle_strength,
                    &copy.expected_value_or_variant,
                    &copy.matcher,
                );
            }
        }
        demoted.push((index, test));
    }
    demoted
}

/// `candidates` with each demoted test's copy in place of the original.
pub(crate) fn ts_rebind_loose_literal_demotions<'a>(
    candidates: &[TypeScriptRelatedCandidate<'a>],
    demoted: &'a [(usize, TypeScriptTest)],
) -> Vec<TypeScriptRelatedCandidate<'a>> {
    candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| {
            demoted
                .iter()
                .find(|(position, _)| *position == index)
                .map_or(*candidate, |(_, test)| candidate.with_test(test))
        })
        .collect()
}

/// The sentence a finding carries when a loose literal pin was read weak
/// for its change.
pub(crate) fn ts_loose_literal_demotion_missing(
    demoted: &[(usize, TypeScriptTest)],
) -> Option<String> {
    let assertion = demoted.iter().find_map(|(_, test)| {
        test.assertions.iter().find(|assertion| {
            assertion.loose_literal_pin
                && matches!(assertion.oracle_kind, OracleKind::RelationalCheck)
        })
    })?;
    let call = assertion
        .rendered_call
        .clone()
        .unwrap_or_else(|| assertion.matcher.clone());
    Some(format!(
        "`{call}` compares with loose `==`, which a value of another type can also satisfy \
         (`\"8080\" == 8080`, `[\"ann\"] == \"ann\"`). Static evidence does not show that this \
         change keeps the value's type, so the assertion reads `relational_check` for it. A \
         strict comparison (`strictEqual` / `deepStrictEqual`) compares the type as well."
    ))
}

/// `true` when `assertion` compares a number literal with a count the
/// language or the mock library always reports as a number: `x.length`,
/// `x.size`, `fn.mock.callCount()` or sinon's `spy.callCount`.
fn observes_a_count(assertion: &TypeScriptAssertion) -> bool {
    literal_type(assertion.expected_value_or_variant.as_deref()) == Some("number")
        && assertion
            .observed_expression
            .as_deref()
            .is_some_and(|observed| {
                [".length", ".size", ".callCount()", ".callCount"]
                    .iter()
                    .any(|suffix| observed.trim().ends_with(suffix))
            })
}

/// `"number"` or `"string"` for the source text of a number or string
/// literal; `None` for an object, an array or no text.
fn literal_type(expected: Option<&str>) -> Option<&'static str> {
    let text = expected?.trim();
    let mut chars = text.chars();
    match chars.next()? {
        '\'' | '"' | '`' => Some("string"),
        c if c.is_ascii_digit() => Some("number"),
        '-' | '.' => chars
            .next()
            .is_some_and(|c| c.is_ascii_digit() || c == '.')
            .then_some("number"),
        _ => None,
    }
}

/// `true` when `old` and `new` are the same code apart from the text inside
/// string literals, apart from number literals, or apart from one arithmetic
/// operator swapped for another, or one comparison operator swapped for
/// another. Each such edit leaves the type of every expression on the line
/// as it was. A literal used as an index (`row[0]` against `row[1]`,
/// `row.at(0)` against `row.at(1)`, or a quoted key) may select another
/// element of unknown type. Neither that edit nor a `BigInt` literal qualifies.
pub(crate) fn ts_edit_keeps_value_types(old: &str, new: &str) -> bool {
    let old_masked = ts_mask_literals_and_comments(old.trim());
    let new_masked = ts_mask_literals_and_comments(new.trim());
    let old_tokens = code_tokens(&old_masked);
    let new_tokens = code_tokens(&new_masked);
    if old_tokens.len() != new_tokens.len() || old_tokens.is_empty() {
        return false;
    }
    let differing: Vec<usize> = (0..old_tokens.len())
        .filter(|&index| old_tokens[index] != new_tokens[index])
        .collect();
    if differing.is_empty() {
        // The code is the same; only literal text differs (comments are not
        // a change the classifier reaches).
        return old.trim() != new.trim() && !has_quoted_index(&old_tokens);
    }
    let numbers_only = differing.iter().all(|&index| {
        is_plain_number(old_tokens[index])
            && is_plain_number(new_tokens[index])
            && !is_index(&old_tokens[..index], &old_tokens[index + 1..])
    });
    let one_operator = |operators: &[&str]| {
        differing.len() == 1
            && operators.contains(&old_tokens[differing[0]])
            && operators.contains(&new_tokens[differing[0]])
    };
    numbers_only || one_operator(&ARITHMETIC_OPERATORS) || one_operator(&COMPARISON_OPERATORS)
}

/// A number literal that is not a `BigInt` (`10n`).
fn is_plain_number(token: &str) -> bool {
    token.starts_with(|c: char| c.is_ascii_digit()) && !token.ends_with('n')
}

/// The literal between these slices selects an element by key or by
/// position. In `[8080, "8080"].at(n)` the two positions compare equal
/// under `==`, but have different types (#19087). Check the method name
/// and the argument boundaries so a nearby number keeps its own evidence.
fn is_index(mut before: &[&str], mut after: &[&str]) -> bool {
    if before.ends_with(&["["]) && after.starts_with(&["]"]) {
        return true;
    }
    loop {
        // A signed position may be counted from the end of the array.
        if let [prefix @ .., "-" | "+"] = before {
            before = prefix;
        }
        if before.ends_with(&[".", "at", "("]) || before.ends_with(&[".", "at", "?", ".", "("]) {
            return after.starts_with(&[")"]) || after.starts_with(&[",", ")"]);
        }
        let ([prefix @ .., "("], [")", suffix @ ..]) = (before, after) else {
            return false;
        };
        before = prefix;
        after = suffix;
    }
}

/// Masked literals keep their quotes and lose their text, so a quoted
/// index has two adjacent quote tokens in the same position as a number.
fn has_quoted_index(tokens: &[&str]) -> bool {
    let quote = |token: &str| matches!(token, "'" | "\"" | "`");
    tokens.windows(2).enumerate().any(|(index, window)| {
        quote(window[0]) && quote(window[1]) && is_index(&tokens[..index], &tokens[index + 2..])
    })
}

/// Masked code split into words (identifiers, keywords, number literals),
/// the operators this guard compares, and single punctuation characters.
fn code_tokens(masked: &str) -> Vec<&str> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut tokens = Vec::new();
    let mut rest = masked;
    loop {
        rest = rest.trim_start();
        let Some(first) = rest.chars().next() else {
            break;
        };
        let length = if is_word(first) {
            let number = first.is_ascii_digit();
            rest.char_indices()
                .find(|&(_, c)| !(is_word(c) || (number && c == '.')))
                .map_or(rest.len(), |(at, _)| at)
        } else {
            ["===", "!==", "**", "<=", ">=", "==", "!="]
                .iter()
                .find(|operator| rest.starts_with(**operator))
                .map_or(first.len_utf8(), |operator| operator.len())
        };
        let (token, tail) = rest.split_at(length);
        tokens.push(token);
        rest = tail;
    }
    tokens
}
