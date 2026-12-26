//! The string a call argument spells, read for a `.length` boundary and for
//! the clauses beside it (#11137, #20342).
//!
//! A person who writes the test for `str.length > 100` rarely types a
//! hundred characters: the argument reads `'1'.repeat(100)`,
//! `` `${'0'.repeat(99)}1` `` or `'0'.repeat(99) + '1'`. Each is a fixed
//! string built from literals alone, so its value is known. Anything that
//! reads a name, a number that is not a plain repeat count, or another method
//! has no known value here.

use super::*;
use oxc_ast::ast::BinaryOperator;

/// Longest string built here, in bytes. A longer repeat reads as unknown.
const MAX_BYTES: usize = 1 << 16;

/// The value of `argument` when it is a string built only from literals.
pub(super) fn literal_string_value(argument: &str) -> Option<String> {
    let argument = argument.trim();
    if argument.len() > MAX_BYTES {
        return None;
    }
    // The common case needs no parse: one quoted run without an escape.
    if let Some(quote) = argument.chars().next().filter(|ch| "'\"".contains(*ch))
        && let Some(body) = argument
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        && !body.contains([quote, '\\', '\r', '\n'])
    {
        return Some(body.to_string());
    }
    if !argument.contains(['\'', '"', '`']) {
        return None;
    }
    parse_on_worker(
        Path::new("argument.ts"),
        argument,
        |_, source, allocator| {
            let expression = Parser::new(allocator, source, SourceType::ts())
                .parse_expression()
                .ok()?;
            string_value(&expression)
        },
    )
    .ok()
    .flatten()
}

pub(super) fn string_value(expression: &Expression<'_>) -> Option<String> {
    let value = match expression {
        Expression::StringLiteral(literal) if !literal.lone_surrogates => literal.value.to_string(),
        Expression::ParenthesizedExpression(inner) => string_value(&inner.expression)?,
        Expression::TemplateLiteral(template) => {
            let mut value = String::new();
            for (at, quasi) in template.quasis.iter().enumerate() {
                if quasi.lone_surrogates {
                    return None;
                }
                value.push_str(quasi.value.cooked.as_ref()?.as_str());
                if let Some(expression) = template.expressions.get(at) {
                    value.push_str(&string_value(expression)?);
                }
            }
            value
        }
        Expression::BinaryExpression(join) if join.operator == BinaryOperator::Addition => {
            string_value(&join.left)? + &string_value(&join.right)?
        }
        Expression::CallExpression(call) if !call.optional => {
            let Expression::StaticMemberExpression(member) = &call.callee else {
                return None;
            };
            let [Argument::NumericLiteral(count)] = call.arguments.as_slice() else {
                return None;
            };
            if member.optional || member.property.name != "repeat" {
                return None;
            }
            let unit = string_value(&member.object)?;
            let count = boundary_input::integer_literal(count.raw.as_deref()?)
                .and_then(|count| usize::try_from(count).ok())?;
            if unit.len().checked_mul(count)? > MAX_BYTES {
                return None;
            }
            unit.repeat(count)
        }
        _ => return None,
    };
    (value.len() <= MAX_BYTES).then_some(value)
}
