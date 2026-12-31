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
//! - the change is a one-for-one line replacement whose old and new lines
//!   give the same property, `return` or binding a value that is a string
//!   whatever its operands are: a template literal, or a `+` chain with a
//!   string or template literal operand, or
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
        && old_line_text.is_some_and(|old| {
            ts_edit_keeps_value_types(old, line_text)
                || ts_edit_keeps_a_string_value(old, line_text)
        })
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
                    copy.error_payload.as_ref(),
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
/// `row.at(0)` against `row.at(1)`, `row["id"]` against `row["qty"]`)
/// selects another element, whose type the line does not show, so it does
/// not qualify; nor does a `BigInt` literal.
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
            && !is_index(&old_tokens, index)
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

/// `true` when the token at `index` is the numeric part of `[n]`, `[−n]`,
/// `.at(n)`, `.at(−n)`, or `?.at(n)` (not `charAt` and similar names).
fn is_index(tokens: &[&str], index: usize) -> bool {
    is_bracket_index(tokens, index) || is_at_method_index(tokens, index)
}

/// `true` when `index` points at the digits of `..[n]..`, `..[±n]..`, or
/// `..[n,]..`.
fn is_bracket_index(tokens: &[&str], index: usize) -> bool {
    let Some(number_idx) = numeric_literal_index(tokens, index) else {
        return false;
    };
    bracket_before_lone_number(tokens, number_idx).is_some()
        && closes_singleton_delimited(tokens, number_idx, "]")
}

/// `true` when `index` points at the digits of `..at(n)..`, `..at(±n)..`,
/// or `..at(n,)..` with `.` immediately before the method name `at`
/// (`row.at` and `row?.at`; the tokenizer emits `?` then `.` before `at`).
fn is_at_method_index(tokens: &[&str], index: usize) -> bool {
    let Some(number_idx) = numeric_literal_index(tokens, index) else {
        return false;
    };
    let Some(paren_open) = paren_before_lone_number(tokens, number_idx) else {
        return false;
    };
    if !closes_singleton_delimited(tokens, number_idx, ")") {
        return false;
    }
    let Some(method_at) = paren_open.checked_sub(1) else {
        return false;
    };
    if tokens.get(method_at) != Some(&"at") {
        return false;
    }
    method_at
        .checked_sub(1)
        .and_then(|dot_idx| tokens.get(dot_idx))
        == Some(&".")
}

/// `true` for a unary `+` or `-` sign token.
fn is_unary_sign(token: &str) -> bool {
    token == "+" || token == "-"
}

/// Bracket that opens a lone numeric index, optionally after unary `+`/`-`.
fn bracket_before_lone_number(tokens: &[&str], number_idx: usize) -> Option<usize> {
    opening_before_lone_number(tokens, number_idx, "[")
}

/// `(` that opens a lone numeric `.at(...)` argument, optionally after unary sign.
fn paren_before_lone_number(tokens: &[&str], number_idx: usize) -> Option<usize> {
    opening_before_lone_number(tokens, number_idx, "(")
}

fn opening_before_lone_number(tokens: &[&str], number_idx: usize, open: &str) -> Option<usize> {
    let before_number = number_idx.checked_sub(1)?;
    if is_unary_sign(tokens.get(before_number)?) {
        let open_idx = number_idx.checked_sub(2)?;
        (tokens.get(open_idx) == Some(&open)).then_some(open_idx)
    } else {
        (tokens.get(before_number) == Some(&open)).then_some(before_number)
    }
}

/// The number is the only expression before `close` or an optional trailing `,`.
fn closes_singleton_delimited(tokens: &[&str], number_idx: usize, close: &str) -> bool {
    match tokens.get(number_idx + 1) {
        Some(&token) if token == close => true,
        Some(&",") => tokens.get(number_idx + 2) == Some(&close),
        _ => false,
    }
}

/// `Some(number_idx)` when `index` is a plain number literal or the digit
/// run after a unary `+`/`-` in source.
fn numeric_literal_index(tokens: &[&str], index: usize) -> Option<usize> {
    let token = tokens.get(index)?;
    if is_plain_number(token) {
        return Some(index);
    }
    None
}

/// `true` when a quoted literal stands alone between `[` and `]`: a property
/// read by key, or a one-element array. Masked literals keep their quotes
/// and lose their text, so the tokens are `[`, quote, quote, `]`.
fn has_quoted_index(tokens: &[&str]) -> bool {
    let quote = |token: &str| matches!(token, "'" | "\"" | "`");
    tokens
        .windows(4)
        .any(|window| window[0] == "[" && quote(window[1]) && quote(window[2]) && window[3] == "]")
}

/// Masked code split into words (identifiers, keywords, number literals),
/// the operators this guard compares, and single punctuation characters.
fn code_tokens(masked: &str) -> Vec<&str> {
    let is_word = |c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '$';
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

/// `true` when `old` and `new` each give the same property key, `return` or
/// binding a value that is a string whatever its operands hold: one template
/// literal, or a `+` chain of plain operands in which a string or template
/// literal stands (`"items: " + count` against `` `items: ${count}` ``).
/// `+` with a string operand concatenates, and every later `+` in the chain
/// concatenates too, so no operand can make either value another type.
pub(crate) fn ts_edit_keeps_a_string_value(old: &str, new: &str) -> bool {
    let (Some((old_target, old_value)), Some((new_target, new_value))) =
        (assigned_value(old), assigned_value(new))
    else {
        return false;
    };
    old_target == new_target && is_always_a_string(old_value) && is_always_a_string(new_value)
}

/// The target and the value text of a line that is one whole `key: value,`
/// property, `return value;` statement or `const name = value;` binding.
/// The closing `,` or `;` is required: without it the value may continue on
/// the next line.
fn assigned_value(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    let body = line
        .strip_suffix(',')
        .or_else(|| line.strip_suffix(';'))?
        .trim_end();
    if let Some(value) = body.strip_prefix("return ") {
        return Some(("return", value.trim()));
    }
    let is_name = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '$')
            && !text.starts_with(|c: char| c.is_ascii_digit())
    };
    for keyword in ["const ", "let ", "var "] {
        if let Some(rest) = body.strip_prefix(keyword) {
            let (name, value) = rest.split_once('=')?;
            let value = value.trim();
            // `==` and `=>` are not a binding's `=`.
            return (is_name(name.trim()) && !value.starts_with(['=', '>']))
                .then_some((name.trim(), value));
        }
    }
    let (key, value) = body.split_once(':')?;
    is_name(key.trim()).then_some((key.trim(), value.trim()))
}

/// `true` when `value` is a `+` chain of plain operands and one operand is a
/// string or template literal. A plain operand is a literal, or names, member
/// reads, numbers and balanced `(..)` / `[..]` groups with no other operator
/// outside a group, so nothing binds looser than `+` (a ternary, `||`, `??`,
/// a comparison) and nothing subtracts from the chain.
fn is_always_a_string(value: &str) -> bool {
    let mut depth = 0usize;
    let mut operand_has_code = false;
    let mut operand_is_literal = false;
    let mut operand_open = false;
    let mut has_string = false;
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' | '`' => {
                // A literal must be a whole operand: `tag`text`` and
                // `"a".length` are calls and reads, not strings.
                if depth == 0 && operand_open {
                    return false;
                }
                if !skip_literal(c, &mut chars) {
                    return false;
                }
                if depth == 0 {
                    operand_open = true;
                    operand_is_literal = true;
                    has_string = true;
                }
            }
            '(' | '[' => {
                depth += 1;
                operand_open = true;
                operand_has_code = true;
            }
            ')' | ']' => {
                let Some(next) = depth.checked_sub(1) else {
                    return false;
                };
                depth = next;
            }
            _ if depth > 0 => {}
            '+' => {
                // `++` and a leading unary `+` are not concatenation.
                if chars.peek() == Some(&'+')
                    || !close_operand(
                        &mut operand_has_code,
                        &mut operand_is_literal,
                        &mut operand_open,
                    )
                {
                    return false;
                }
            }
            c if c.is_whitespace() => {
                // `a b` is not one operand (`x in y`, `typeof x`, `await x`).
                if operand_open
                    && chars
                        .peek()
                        .is_some_and(|next| !next.is_whitespace() && *next != '+')
                {
                    return false;
                }
            }
            c if crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.') => {
                if operand_is_literal {
                    return false;
                }
                operand_open = true;
                operand_has_code = true;
            }
            _ => return false,
        }
    }
    depth == 0
        && close_operand(
            &mut operand_has_code,
            &mut operand_is_literal,
            &mut operand_open,
        )
        && has_string
}

/// Ends the operand being read. `true` when there was one and it was not a
/// literal joined to other code.
fn close_operand(has_code: &mut bool, is_literal: &mut bool, open: &mut bool) -> bool {
    let whole = *open && !(*has_code && *is_literal);
    *has_code = false;
    *is_literal = false;
    *open = false;
    whole
}

/// Consumes a literal opened by `quote` up to its closing quote. A template
/// may hold `${..}` holes; a hole that itself holds a quote or a brace is
/// refused, so the scan never mistakes nested text for the closing quote.
fn skip_literal(quote: char, chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> bool {
    let mut in_hole = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' if !in_hole => {
                if chars.next().is_none() {
                    return false;
                }
            }
            '$' if quote == '`' && !in_hole && chars.peek() == Some(&'{') => {
                let _brace = chars.next();
                in_hole = true;
            }
            '}' if in_hole => in_hole = false,
            '\'' | '"' | '`' | '{' if in_hole => return false,
            c if c == quote && !in_hole => return true,
            _ => {}
        }
    }
    false
}
