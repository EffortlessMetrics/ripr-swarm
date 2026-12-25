//! RIPR-SPEC-0250 rule 1 (amended for #17983): a `toEqual` / `toStrictEqual`
//! whose expected object or array literal leaves part of the value unpinned.
//!
//! `expect(build("bo", 40)).toEqual({ name: "bo", level: expect.any(Number) })`
//! compares `name` exactly and accepts any number for `level`, and
//! `expect(got).toEqual({ ...got, name: "bo" })` compares every field but
//! `name` with itself. Such a matcher is a partial check: it pins only the
//! top-level keys it writes as scalar literals, as `toMatchObject` with those
//! keys would. The reader reports those keys so the match-object rule can
//! credit a change to one of them and nothing else.

use super::*;
use oxc_ast::ast::{ArrayExpressionElement, ObjectExpression, ObjectPropertyKind, PropertyKind};

/// Nesting depth past which the expected literal reads as unpinned.
const MAX_DEPTH: usize = 24;

/// The reading of a partial `toEqual` / `toStrictEqual` expected literal.
pub(crate) struct PartialEqualExpected {
    /// For an object literal, a flat object text holding the top-level keys
    /// the literal pins with a scalar literal (`{ name: "bo" }`, or `{}` when
    /// it pins none). `None` for an array literal.
    pub(crate) pinned_object: Option<String>,
}

/// `Some` when `arg` is an object or array literal that holds, at any depth,
/// an asymmetric matcher or a spread of the observed value. `observed` is the
/// source text of the `expect(...)` argument.
pub(crate) fn partial_equal_expected(
    arg: &Argument<'_>,
    source: &str,
    observed: Option<&str>,
) -> Option<PartialEqualExpected> {
    let expression = arg.as_expression()?.get_inner_expression();
    if !matches!(
        expression,
        Expression::ObjectExpression(_) | Expression::ArrayExpression(_)
    ) || !holds_unpinned_part(expression, source, observed, 0)
    {
        return None;
    }
    let pinned_object = match expression {
        Expression::ObjectExpression(object) => Some(pinned_object_text(object, source)),
        _ => None,
    };
    Some(PartialEqualExpected { pinned_object })
}

fn holds_unpinned_part(
    expression: &Expression<'_>,
    source: &str,
    observed: Option<&str>,
    depth: usize,
) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    let expression = expression.get_inner_expression();
    if is_asymmetric_matcher_expression(expression) {
        return true;
    }
    let part = |inner: &Expression<'_>| holds_unpinned_part(inner, source, observed, depth + 1);
    let spread = |argument: &Expression<'_>| {
        spread_repeats_observed(argument, source, observed) || part(argument)
    };
    match expression {
        Expression::ObjectExpression(object) => {
            object.properties.iter().any(|property| match property {
                ObjectPropertyKind::SpreadProperty(element) => spread(&element.argument),
                ObjectPropertyKind::ObjectProperty(property) => part(&property.value),
            })
        }
        Expression::ArrayExpression(array) => array.elements.iter().any(|element| match element {
            ArrayExpressionElement::SpreadElement(element) => spread(&element.argument),
            ArrayExpressionElement::Elision(_) => false,
            other => other.as_expression().is_some_and(part),
        }),
        _ => false,
    }
}

/// A spread of the value under test: the same tokens as the `expect(...)`
/// argument, or a call of the same callee as an observed call.
fn spread_repeats_observed(
    argument: &Expression<'_>,
    source: &str,
    observed: Option<&str>,
) -> bool {
    let Some(observed) = observed else {
        return false;
    };
    let argument = strip_await(argument);
    let Some(text) = span_text(argument.span(), source) else {
        return false;
    };
    if token_sequence(text) == token_sequence(observed.trim().trim_start_matches("await ")) {
        return true;
    }
    let Expression::CallExpression(call) = argument else {
        return false;
    };
    let Some(callee) = span_text(call.callee.span(), source) else {
        return false;
    };
    let callee = token_sequence(callee);
    let observed = token_sequence(observed.trim().trim_start_matches("await "));
    observed
        .strip_prefix(callee.as_str())
        .is_some_and(|rest| rest.starts_with('(') && rest.ends_with(')'))
}

fn strip_await<'a, 'b>(expression: &'b Expression<'a>) -> &'b Expression<'a> {
    match expression.get_inner_expression() {
        Expression::AwaitExpression(awaited) => awaited.argument.get_inner_expression(),
        other => other,
    }
}

fn span_text(span: oxc_span::Span, source: &str) -> Option<&str> {
    source.get(span.start as usize..span.end as usize)
}

fn token_sequence(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

/// The flat object text of the top-level keys `object` pins with a scalar
/// literal. A spread may carry any key, so it drops the keys written before
/// it; a computed key may be any key, so it drops them too. A key written
/// again with a value that is not a scalar literal is no longer pinned.
fn pinned_object_text(object: &ObjectExpression<'_>, source: &str) -> String {
    let mut pinned: Vec<(String, &str)> = Vec::new();
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            pinned.clear();
            continue;
        };
        let key = match &property.key {
            _ if property.computed => None,
            PropertyKey::StaticIdentifier(identifier) => Some(identifier.name.to_string()),
            PropertyKey::StringLiteral(literal) => Some(literal.value.to_string()),
            _ => None,
        }
        .filter(|key| {
            !key.is_empty()
                && key != "__proto__"
                && key
                    .chars()
                    .all(|ch| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch))
        });
        let Some(key) = key else {
            pinned.clear();
            continue;
        };
        pinned.retain(|(known, _)| *known != key);
        if property.kind != PropertyKind::Init || property.method || property.shorthand {
            continue;
        }
        let value = property.value.get_inner_expression();
        if !is_scalar_literal(value) {
            continue;
        }
        if let Some(text) = span_text(value.span(), source) {
            pinned.push((key, text));
        }
    }
    if pinned.is_empty() {
        return "{}".to_string();
    }
    let entries: Vec<String> = pinned
        .iter()
        .map(|(key, value)| format!("{key}: {value}"))
        .collect();
    format!("{{ {} }}", entries.join(", "))
}

fn is_scalar_literal(expression: &Expression<'_>) -> bool {
    match expression {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::UnaryExpression(unary) => {
            unary.operator == oxc_ast::ast::UnaryOperator::UnaryNegation
                && matches!(
                    unary.argument.get_inner_expression(),
                    Expression::NumericLiteral(_)
                )
        }
        _ => false,
    }
}
