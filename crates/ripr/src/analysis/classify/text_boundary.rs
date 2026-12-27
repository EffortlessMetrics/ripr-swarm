//! A changed character comparison whose related tests pass the character
//! inside a text (#5305).
//!
//! In `for digit in input.bytes() { if digit > b'9' { .. } }` the compared
//! value is one character of `input`, so a test that calls the owner with
//! `"192a"` passes the boundary character `9` although no argument is
//! `b'9'`. ripr does not follow which characters of a text reach the
//! comparison. It must then neither credit the boundary, since the loop may
//! stop earlier, nor report the boundary input as missing, since an agent
//! would add a test that is already there. This reading only names that
//! uncertainty. It never raises a finding.
//!
//! It speaks only when the compared operand is traced back to the text
//! parameter ([`origin`]). A character of another parameter, or one at a
//! fixed place where the text holds something else, keeps the gap.

mod origin;

use super::activation::{
    ActivationWithBoundaryInput, comparison_operands, condition_without_layout,
    has_observed_boundary_equality, returned_comparison_view,
};
use super::context::ProbeContext;
use super::infection::boolean_conditions;
use super::owner_value_sink::parse_expression;
use crate::analysis::language::mask_rust_comments;
use crate::domain::{DiscriminatorShape, OracleStrength, ProbeFamily, ValueContext};
use crate::value_origins::LocatedValueFact;
use origin::{Position, text_origin};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList},
};

/// Marks the reason in a stage summary, so a generic "no boundary input"
/// line is not printed beside it.
pub(super) const TEXT_HOLDS_BOUNDARY: &str = "a related test passes text that holds ";

/// The longest text literal the reason quotes.
const QUOTED_TEXT_LIMIT: usize = 40;

pub(in crate::analysis) fn refine_text_boundary(
    context: &ProbeContext<'_>,
    gathered: &mut ActivationWithBoundaryInput,
) {
    if gathered.literal_length_boundary.is_some()
        || gathered.slice_counter_boundary.is_some()
        || has_observed_boundary_equality(&gathered.activation)
    {
        return;
    }
    let Some(reason) = held_boundary(context, gathered) else {
        return;
    };
    gathered
        .activation
        .missing_discriminators
        .retain(|fact| fact.shape != DiscriminatorShape::Boundary);
    // A reason already named (an operand ripr cannot read, a guard that
    // decides) stays first: it says more about the condition.
    gathered.unresolved_boundary = Some(match gathered.unresolved_boundary.take() {
        Some(named) => format!("{named}; {reason}"),
        None => reason,
    });
}

fn held_boundary(
    context: &ProbeContext<'_>,
    gathered: &ActivationWithBoundaryInput,
) -> Option<String> {
    let probe = context.boundary_probe();
    let owner = context.owner_fn?;
    let (expression, before) = match probe.family {
        ProbeFamily::Predicate => (probe.expression.clone(), probe.before.clone()),
        // A returned comparison shares the predicate's gap. Without one its
        // own readings may credit the returned value, so they stand.
        ProbeFamily::ReturnValue
            if gathered
                .activation
                .missing_discriminators
                .iter()
                .any(|fact| fact.shape == DiscriminatorShape::Boundary) =>
        {
            let view = returned_comparison_view(probe)?;
            (view.expression, view.before)
        }
        _ => return None,
    };
    let characters = changed_characters(&expression, before.as_deref())?;
    let mut parameter = None;
    let mut wanted = Vec::new();
    for (operand, literal) in &characters {
        let (source, position) = text_origin(owner, operand)?;
        if parameter.get_or_insert_with(|| source.clone()) != &source {
            return None;
        }
        wanted.push((position, character(literal)?));
    }
    let parameter = parameter?;
    let text = gathered
        .activation
        .observed_values
        .iter()
        .filter(|fact| fact.context == ValueContext::FunctionArgument)
        .filter(|fact| {
            context
                .related_tests
                .iter()
                .any(|(test, _)| checks_result(test, fact))
        })
        .filter_map(|fact| {
            let (name, value) = fact.value.split_once(" = ")?;
            (name == parameter).then_some((fact, value))
        })
        .find_map(|(fact, value)| {
            let text = holding_text(&wanted, value)?;
            // The value reader also sees a literal in a comment beside the
            // argument; the call does not pass that one.
            mask_rust_comments(&fact.text)
                .contains(&text)
                .then_some(text)
        })?;
    let quoted = if text.chars().count() <= QUOTED_TEXT_LIMIT && !text.contains('\n') {
        format!(" (`{text}`)")
    } else {
        String::new()
    };
    let mut boundaries = characters
        .into_iter()
        .map(|(_, literal)| literal)
        .collect::<Vec<_>>();
    boundaries.sort();
    boundaries.dedup();
    Some(format!(
        "{TEXT_HOLDS_BOUNDARY}the changed boundary [{}] to `{}`{quoted}, and ripr does not follow which characters of a text reach the comparison",
        boundaries.join(", "),
        owner.name
    ))
}

/// Whether `fact` lies in `test` and that test checks something. A test with
/// no real assertion has a clearer gap: the assertion.
fn checks_result(test: &crate::analysis::rust_index::TestSummary, fact: &LocatedValueFact) -> bool {
    fact.file.as_ref() == Some(&test.file)
        && (test.start_line..=test.end_line).contains(&fact.line)
        && test.assertions.iter().any(|assertion| {
            !matches!(
                assertion.strength,
                OracleStrength::Smoke | OracleStrength::None
            )
        })
}

/// The operand and the character literal of each changed comparison. `None`
/// when a changed condition is not a comparison with one, such as a bound on
/// a count beside it or a flag: an input at that condition is another
/// question.
fn changed_characters(expression: &str, before: Option<&str>) -> Option<Vec<(String, String)>> {
    let new = boolean_conditions(expression);
    let old = before.map(boolean_conditions).unwrap_or_default();
    let changed = if new.len() == old.len() {
        new.iter()
            .zip(&old)
            .filter(|(new, old)| condition_without_layout(new) != condition_without_layout(old))
            .map(|(new, _)| *new)
            .collect::<Vec<_>>()
    } else {
        new
    };
    changed
        .into_iter()
        .map(|condition| {
            let (left, right) = comparison_operands(condition)?;
            let (left, right) = (bare_operand(&left), bare_operand(&right));
            match (character(left), character(right)) {
                (None, Some(_)) => Some((left.to_string(), right.to_string())),
                (Some(_), None) => Some((right.to_string(), left.to_string())),
                _ => None,
            }
        })
        .collect()
}

/// `operand` without the borrow or dereference around it, and without a
/// parenthesis the cut into conditions left open.
fn bare_operand(operand: &str) -> &str {
    let mut operand = operand.trim_start_matches(['*', '&', ' ']).trim_end();
    loop {
        let opened = operand.matches('(').count();
        let closed = operand.matches(')').count();
        operand = match (opened, closed) {
            (opened, closed) if opened > closed && operand.starts_with('(') => &operand[1..],
            (opened, closed) if closed > opened && operand.ends_with(')') => {
                &operand[..operand.len() - 1]
            }
            _ => return operand.trim(),
        };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Character {
    Char(char),
    Byte(u8),
}

fn character(literal: &str) -> Option<Character> {
    if !literal.ends_with('\'') {
        return None;
    }
    let ast::Expr::Literal(literal) = parse_expression(literal)? else {
        return None;
    };
    match literal.kind() {
        ast::LiteralKind::Char(ch) => ch.value().ok().map(Character::Char),
        ast::LiteralKind::Byte(byte) => byte.value().ok().map(Character::Byte),
        _ => None,
    }
}

/// `argument` as it is written in the test, when it is one text literal that
/// holds every wanted character at a place the comparison can read.
fn holding_text(wanted: &[(Position, Character)], argument: &str) -> Option<String> {
    if !argument.contains('"') {
        return None;
    }
    let literal = text_literal(parse_expression(argument)?)?;
    let bytes = match literal.kind() {
        ast::LiteralKind::String(text) => text.value().ok()?.into_owned().into_bytes(),
        ast::LiteralKind::ByteString(text) => text.value().ok()?.into_owned(),
        _ => return None,
    };
    let held = |position: Position, character: Character| {
        let byte = match character {
            Character::Byte(byte) => Some(byte),
            Character::Char(ch) => u8::try_from(ch).ok().filter(u8::is_ascii),
        };
        match (character, std::str::from_utf8(&bytes)) {
            (Character::Char(ch), Ok(text)) => match position {
                Position::Any => text.contains(ch),
                Position::Char(at) => text.chars().nth(at) == Some(ch),
                Position::Last => text.ends_with(ch),
                Position::Byte(at) => byte.is_some() && bytes.get(at).copied() == byte,
            },
            _ => match position {
                Position::Any => byte.is_some_and(|byte| bytes.contains(&byte)),
                Position::Last => byte.is_some() && bytes.last().copied() == byte,
                Position::Byte(at) | Position::Char(at) => {
                    byte.is_some() && bytes.get(at).copied() == byte
                }
            },
        }
    };
    (!wanted.is_empty()
        && wanted
            .iter()
            .all(|(position, character)| held(*position, *character)))
    .then(|| literal.syntax().text().to_string())
}

/// The text literal `expr` passes unchanged: written in place, borrowed, or
/// through a conversion that keeps every character.
fn text_literal(expr: ast::Expr) -> Option<ast::Literal> {
    match expr {
        ast::Expr::Literal(literal) => Some(literal),
        ast::Expr::ParenExpr(paren) => text_literal(paren.expr()?),
        ast::Expr::RefExpr(reference) => text_literal(reference.expr()?),
        ast::Expr::MethodCallExpr(call) => {
            let keeps_text = matches!(
                &*call.name_ref()?.text(),
                "as_bytes" | "as_ref" | "as_str" | "into" | "to_owned" | "to_string" | "to_vec"
            );
            let bare = call.arg_list()?.args().next().is_none();
            (keeps_text && bare).then(|| text_literal(call.receiver()?))?
        }
        ast::Expr::CallExpr(call) => {
            let path = call.expr()?.syntax().text().to_string();
            let mut arguments = call.arg_list()?.args();
            let argument = arguments.next()?;
            (path == "String::from" && arguments.next().is_none())
                .then(|| text_literal(argument))?
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
