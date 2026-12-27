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

mod checked;
mod origin;

use super::activation::{
    ActivationWithBoundaryInput, UNRESOLVED_CALL_IDENTITY, comparison_operands,
    condition_without_layout, has_observed_boundary_equality, returned_comparison_view,
};
use super::context::ProbeContext;
use super::infection::signed_conditions;
use super::owner_value_sink::parse_expression;
use crate::domain::{DiscriminatorShape, ProbeFamily, ValueContext};
use checked::checked_arguments;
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
        // The call that passes the text may be another function's.
        || gathered.unresolved_boundary.as_deref() == Some(UNRESOLVED_CALL_IDENTITY)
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
    // A reason already named, such as a guard that decides, stays first. One
    // that calls the operand unknown is replaced: it is a character of the
    // text, and more literal inputs would not settle it.
    gathered.unresolved_boundary = Some(match gathered.unresolved_boundary.take() {
        Some(named) if !named.starts_with("boundary operand") => format!("{named}; {reason}"),
        _ => reason,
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
        let (source, position) = text_origin(owner, operand, literal)?;
        if parameter.get_or_insert_with(|| source.clone()) != &source {
            return None;
        }
        wanted.push((position, character(literal)?));
    }
    let parameter = parameter?;
    // The value reader has placed these calls at the owner.
    let passed = gathered
        .activation
        .observed_values
        .iter()
        .filter(|fact| fact.context == ValueContext::FunctionArgument)
        .filter_map(|fact| {
            let (name, value) = fact.value.split_once(" = ")?;
            (name == parameter).then_some((fact, holding_text(&wanted, value)?))
        })
        .collect::<Vec<_>>();
    if passed.is_empty() {
        return None;
    }
    let text = context.related_tests.iter().find_map(|(test, _)| {
        let mut passed = passed
            .iter()
            .filter(|(fact, _)| {
                fact.file.as_ref() == Some(&test.file)
                    && (test.start_line..=test.end_line).contains(&fact.line)
            })
            .peekable();
        passed.peek()?;
        let checked = checked_arguments(test, owner, &parameter)?;
        passed
            .find(|(_, text)| {
                checked.iter().any(|argument| {
                    holding_text(&wanted, argument)
                        // The value reader drops the prefix of a byte string.
                        // A raw string reads otherwise, so it matches nothing.
                        .is_some_and(|written| {
                            written.strip_prefix('b').unwrap_or(&written) == text
                        })
                })
            })
            .map(|(_, text)| text.clone())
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

/// The operand and the character literal of each changed comparison. `None`
/// when a changed condition is not a comparison with one, such as a bound on
/// a count beside it or a flag: an input at that condition is another
/// question.
fn changed_characters(expression: &str, before: Option<&str>) -> Option<Vec<(String, String)>> {
    let new = signed_conditions(expression, false);
    let old = before
        .map(|before| signed_conditions(before, false))
        .unwrap_or_default();
    let same = |one: &(bool, &str), other: &(bool, &str)| {
        one.0 == other.0 && condition_without_layout(one.1) == condition_without_layout(other.1)
    };
    let changed = if new.len() == old.len() {
        new.iter()
            .zip(&old)
            .filter(|(new, old)| !same(new, old))
            .map(|(new, _)| new.1)
            .collect::<Vec<_>>()
    } else {
        // The boundary of a removed condition stands in no comparison left.
        if old.iter().any(|old| !new.iter().any(|new| same(new, old))) {
            return None;
        }
        new.iter()
            .filter(|new| !old.iter().any(|old| same(new, old)))
            .map(|new| new.1)
            .collect()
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
                Position::From(at) => text
                    .char_indices()
                    .any(|(place, held)| place >= at && held == ch),
                Position::Byte(at) => byte.is_some() && bytes.get(at).copied() == byte,
            },
            _ => match position {
                Position::Any => byte.is_some_and(|byte| bytes.contains(&byte)),
                Position::Last => byte.is_some() && bytes.last().copied() == byte,
                Position::From(at) => bytes.iter().skip(at).any(|held| Some(*held) == byte),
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
                call.name_ref()?.text(),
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
