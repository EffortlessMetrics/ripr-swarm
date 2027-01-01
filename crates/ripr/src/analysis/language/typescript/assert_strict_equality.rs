//! #17786: `assert(actual === literal)` is an exact-value check.
//!
//! `assert(get({ a: 1 }, 'a') === 1)` and `assert.ok(x === 'b')` pass only
//! when the compared expression is strictly equal to the literal, as
//! `assert.strictEqual(actual, literal)` does. Read as a plain truthiness
//! check, the test looked too weak to notice a change it does notice, and
//! the advice asked for an assertion the test already has.
//!
//! Only `===` with a scalar literal on exactly one side is read. `==`
//! coerces, `!==` rules out one value, a comparison of two expressions
//! names no fixed expected value, and two literals compare nothing the
//! code under test produced: all of those keep the truthiness reading.

use super::*;
use oxc_ast::ast::{BinaryOperator, CallExpression, UnaryOperator};
use oxc_span::GetSpan;

/// A string, number, boolean or `null` literal, or a sign applied directly
/// to a numeric literal: the scalar spellings of `is_literal_argument`.
fn scalar_literal(expression: &Expression<'_>) -> bool {
    match expression {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::UnaryExpression(unary) => {
            matches!(
                unary.operator,
                UnaryOperator::UnaryNegation | UnaryOperator::UnaryPlus
            ) && matches!(unary.argument, Expression::NumericLiteral(_))
        }
        _ => false,
    }
}

/// The exact-value assertion a truthiness call (`assert(x)`, `assert.ok(x)`,
/// chai `assert.isOk(x)` / `assert.isTrue(x)`) stands for when its first
/// argument is `<expression> === <scalar literal>` in either order, or
/// `None` to keep the truthiness reading. `callee_text` is the callee as
/// written (`assert`, `assert.ok`).
pub(crate) fn strict_equality_truthiness_assertion(
    call: &CallExpression<'_>,
    source: &SourceText<'_>,
    method: &str,
    callee_text: &str,
    projection_scope: &[Statement<'_>],
) -> Option<TypeScriptAssertion> {
    if !matches!(method, "ok" | "isOk" | "isTrue") {
        return None;
    }
    let Expression::BinaryExpression(binary) = call.arguments.first()?.as_expression()? else {
        return None;
    };
    if binary.operator != BinaryOperator::StrictEquality {
        return None;
    }
    let (actual, expected) = match (scalar_literal(&binary.left), scalar_literal(&binary.right)) {
        (false, true) => (&binary.left, &binary.right),
        (true, false) => (&binary.right, &binary.left),
        _ => return None,
    };
    let text = |expression: &Expression<'_>| {
        let span = expression.span();
        source
            .get(span.start as usize..span.end as usize)
            .map(|text| text.trim().to_string())
    };
    let observed_expression = text(actual)?;
    let expected_value = Some(text(expected)?);
    // RIPR-SPEC-0243 rule 9b (#18871): `assert(Boolean(x) === true)` and
    // `assert((x > 0) === true)` pin a boolean projection, not the value, so
    // they keep the truthiness reading they had before #17786.
    let exact = (OracleKind::ExactValue, OracleStrength::Strong);
    if demote_boolean_projection(
        exact.clone(),
        Some(actual),
        Some(expected),
        projection_scope,
        method,
        false,
        source,
    ) != exact
    {
        return None;
    }
    let oracle_strength = OracleStrength::Strong;
    let oracle_confidence = derive_oracle_confidence(&oracle_strength, &expected_value, None);
    Some(TypeScriptAssertion {
        matcher: method.to_string(),
        argument_count: call.arguments.len(),
        line: source.line_for_offset(call.span.start as usize),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength,
        mock_payload: None,
        error_payload: None,
        observed_start: Some(actual.span().start),
        observed_file_len: None,
        observed_expression: Some(observed_expression),
        expected_value_or_variant: expected_value,
        has_dynamic_matcher_arg: false,
        dynamic_expected_text: None,
        oracle_confidence,
        rendered_call: Some(format!("{callee_text}(... === ...)")),
        loose_number_expected: false,
        expected_object_const: None,
        loose_literal_pin: false,
        // `===` is the comparison `assert.strictEqual` makes.
        settles_subject: false,
        compares_reference_identity: true,
    })
}
