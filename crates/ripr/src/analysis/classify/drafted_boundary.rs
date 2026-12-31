//! The concrete drafted boundary assertion behind repair starts and agent
//! packets: when the analyzer's static model can pin the equality-boundary
//! input from the related tests' own owner-call rows and fold the owner's
//! returned expression at that input, the guidance drafts
//! `assert_eq!(owner(<boundary inputs>), <value>)` instead of stopping at
//! the placeholder template one derivation short.
//!
//! Discipline (the wrong-actionable-signal invariant): the drafted EXPECTED
//! value comes only from the bounded integer fold over the CURRENT behavior
//! at the boundary input, and only where that model is strong — the
//! predicate-boundary shapes whose comparison operands are owner parameters
//! and whose branch values are plain integer arithmetic over those
//! parameters. Anything the fold cannot evaluate keeps the
//! `/* expected */` placeholder while the concrete INPUT side still emits.
//! The draft is static evidence: ripr has not run or verified anything, and
//! the developer confirms the expected value before relying on the test.

use crate::analysis::rust_index::FunctionSummary;
use crate::domain::DraftedBoundaryAssertion;

/// Draft the concrete boundary assertion, or `None` when the model is not
/// strong enough to pin the input (or to fold the expected value).
///
/// `tested_operand` is the compared operand a test varies and
/// `boundary_operand` the one whose observed value pins the boundary, both
/// already oriented by the caller (`PredicateBoundaryOperand`). `call_rows`
/// are the related tests' direct owner-call argument texts in owner
/// parameter order. `expression` is the changed predicate, read only for
/// its comparison operator, which selects the branch the boundary input
/// executes.
pub(in crate::analysis) fn drafted_boundary_assertion(
    owner_fn: &FunctionSummary,
    tested_operand: &str,
    boundary_operand: &str,
    expression: &str,
    predicate_line: usize,
    call_rows: &[Vec<String>],
) -> Option<DraftedBoundaryAssertion> {
    // A compound condition (`a > b && c`) does not reduce to one equality
    // boundary input, so refuse rather than guess.
    if expression.contains("&&") || expression.contains("||") {
        return None;
    }
    // The equality-boundary input is where the operands compare equal; the
    // predicate holds there only for the non-strict and equality forms.
    let boundary_holds = comparison_operator(expression);
    let boundary_holds = matches!(boundary_holds, Some(">=" | "<=" | "=="));
    let parameters = crate::analysis::classify::activation::function_parameters(owner_fn);
    let tested_index = parameter_index(&parameters, tested_operand)?;
    let boundary_index = parameter_index(&parameters, boundary_operand)?;
    if tested_index == boundary_index {
        return None;
    }
    // Every drafted argument must be a paste-ready plain integer literal:
    // floats (`50.0`), computed arguments (`base + 1`) and identifiers have
    // no pinned value, so a row containing one cannot draft a concrete call.
    let literal_rows: Vec<&Vec<String>> = call_rows
        .iter()
        .filter(|row| row.len() == parameters.len() && row.iter().all(|arg| plain_integer(arg)))
        .collect();
    let mut boundary_values: Vec<(String, String)> = literal_rows // (normalized, spelling)
        .iter()
        .map(|row| {
            (
                comparable_integer(&row[boundary_index]),
                row[boundary_index].clone(),
            )
        })
        .collect();
    boundary_values.sort_by(|a, b| a.1.cmp(&b.1));
    boundary_values.dedup_by(|a, b| a.0 == b.0);
    if boundary_values.len() != 1 {
        // Zero rows, or several distinct boundary operand values: the
        // equality boundary is not pinned to one input.
        return None;
    }
    let boundary_value = boundary_values.remove(0).1;
    // Deterministic row choice: the smallest tested-input literal among the
    // rows that already pass the boundary value.
    let mut candidates: Vec<&Vec<String>> = literal_rows
        .iter()
        .copied()
        .filter(|row| {
            comparable_integer(&row[boundary_index]) == comparable_integer(&boundary_value)
        })
        .collect();
    candidates.sort_by_key(|row| {
        (
            parse_integer(&row[tested_index]).unwrap_or(i64::MAX),
            row.join(", "),
        )
    });
    let row = candidates.first()?;
    let mut arguments = (*row).clone();
    arguments[tested_index] = boundary_value.clone();
    // The expected side stays a placeholder unless the owner's branch value
    // at the boundary input folds under the bounded arithmetic. The branch
    // is picked by whether the predicate holds at the equality boundary:
    // the tail-if reader names the arm the holding boundary executes and
    // the arm a failing boundary executes; explicit-return bodies fall back
    // to the registered return facts (first at/after the predicate, then
    // the following one). A model that does not expose the branch refuses
    // instead of guessing, because a wrong drafted value is worse than a
    // placeholder.
    let branch = if let Some([holding, failing]) =
        crate::analysis::classify::flow::predicate_branch_values(owner_fn, predicate_line)
    {
        if boundary_holds { holding } else { failing }
    } else {
        let texts = crate::analysis::classify::flow::returned_value_texts_at(
            Some(owner_fn),
            predicate_line,
        );
        let index = if boundary_holds { 0 } else { 1 };
        texts.get(index).cloned()
    };
    let bindings: Vec<(&str, i64)> = parameters
        .iter()
        .zip(arguments.iter())
        .map(|(parameter, argument)| Some((parameter.as_str(), parse_integer(argument)?)))
        .collect::<Option<Vec<_>>>()?;
    let expected = branch
        .as_deref()
        .and_then(|branch| fold_integer(branch, &bindings));
    Some(DraftedBoundaryAssertion {
        arguments,
        expected,
    })
}

fn comparison_operator(expression: &str) -> Option<&'static str> {
    // Longest forms first, so `>=` is not read as `>`.
    [">=", "<=", "==", "!=", ">", "<"]
        .into_iter()
        .find(|operator| expression.contains(operator))
}

fn parameter_index(parameters: &[String], operand: &str) -> Option<usize> {
    if operand.is_empty() {
        return None;
    }
    parameters.iter().position(|parameter| parameter == operand)
}

/// A plain integer literal: optional sign, digits with `_` separators, no
/// suffix, no decimal point. Suffixes and floats are refused so the drafted
/// call never mis-states a value's type or rounding.
fn plain_integer(text: &str) -> bool {
    let trimmed = text.trim();
    let body = trimmed.strip_prefix('-').unwrap_or(trimmed);
    !body.is_empty() && body.chars().all(|ch| ch.is_ascii_digit() || ch == '_')
}

fn comparable_integer(text: &str) -> String {
    text.trim().replace('_', "")
}

fn parse_integer(text: &str) -> Option<i64> {
    text.trim().replace('_', "").parse::<i64>().ok()
}

/// Fold a branch value expression under the pinned parameter bindings.
/// Grammar: whitespace, parentheses, `+`/`-`, plain integer literals, and
/// owner parameters whose drafted argument pins the value. Everything else
/// (calls, casts, multiplication, other identifiers, string/char forms)
/// refuses: the fold claims only what it evaluates exactly.
fn fold_integer(expression: &str, bindings: &[(&str, i64)]) -> Option<String> {
    let tokens = tokenize(expression)?;
    let mut position = 0usize;
    let value = parse_sum(&tokens, &mut position, bindings)?;
    if position != tokens.len() {
        return None;
    }
    Some(value.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Number(i64),
    Parameter(String),
    Plus,
    Minus,
    Open,
    Close,
}

fn tokenize(expression: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = expression.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() {
            index += 1;
            continue;
        }
        match ch {
            '+' => {
                tokens.push(Token::Plus);
                index += 1;
            }
            '-' => {
                tokens.push(Token::Minus);
                index += 1;
            }
            '(' => {
                tokens.push(Token::Open);
                index += 1;
            }
            ')' => {
                tokens.push(Token::Close);
                index += 1;
            }
            '0'..='9' => {
                let start = index;
                while index < chars.len() && (chars[index].is_ascii_digit() || chars[index] == '_')
                {
                    index += 1;
                }
                let text: String = chars[start..index].iter().collect();
                tokens.push(Token::Number(parse_integer(&text)?));
            }
            ch if ch == '_' || ch.is_alphabetic() => {
                let start = index;
                while index < chars.len()
                    && (chars[index] == '_' || crate::analysis::is_name_letter(chars[index]))
                {
                    index += 1;
                }
                let text: String = chars[start..index].iter().collect();
                tokens.push(Token::Parameter(text));
            }
            _ => return None,
        }
    }
    Some(tokens)
}

fn parse_sum(tokens: &[Token], position: &mut usize, bindings: &[(&str, i64)]) -> Option<i64> {
    let mut value = parse_term(tokens, position, bindings)?;
    while *position < tokens.len() {
        match tokens[*position] {
            Token::Plus => {
                *position += 1;
                value = value.checked_add(parse_term(tokens, position, bindings)?)?;
            }
            Token::Minus => {
                *position += 1;
                value = value.checked_sub(parse_term(tokens, position, bindings)?)?;
            }
            _ => break,
        }
    }
    Some(value)
}

fn parse_term(tokens: &[Token], position: &mut usize, bindings: &[(&str, i64)]) -> Option<i64> {
    match tokens.get(*position)? {
        Token::Minus => {
            // Unary minus binds the term that follows.
            *position += 1;
            let value = parse_term(tokens, position, bindings)?;
            value.checked_neg()
        }
        Token::Number(value) => {
            *position += 1;
            Some(*value)
        }
        Token::Parameter(name) => {
            *position += 1;
            bindings
                .iter()
                .find(|(binding, _)| binding == name)
                .map(|(_, value)| *value)
        }
        Token::Open => {
            *position += 1;
            let value = parse_sum(tokens, position, bindings)?;
            if tokens.get(*position) != Some(&Token::Close) {
                return None;
            }
            *position += 1;
            Some(value)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
