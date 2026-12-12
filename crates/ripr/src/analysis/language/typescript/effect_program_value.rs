//! Concrete payloads for one bounded Effect owner invocation.
//!
//! The test interpreter supplies the values of this invocation's arguments.
//! Scalar evaluation is shared with the TypeScript predicate evaluator;
//! object constants retain their existing exact-field projection contract.

use super::*;
use oxc_syntax::operator::UnaryOperator;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Literal {
    Null,
    Bool(bool),
    Number(u64),
    String(String),
    Object(BTreeMap<String, Literal>),
}

impl Literal {
    fn compound(&self) -> bool {
        matches!(self, Self::Object(_))
    }
}

/// Exact assertion semantics within the admitted literal domain. Literal
/// object expressions do not supply reference identity to `toBe`.
pub(super) fn exact_assertion_accepts(actual: &str, expected: &str, matcher: &str) -> Option<bool> {
    if !matches!(matcher, "toBe" | "toEqual" | "toStrictEqual") {
        return None;
    }
    let actual = literal(actual)?;
    let expected = literal(expected)?;
    if matcher == "toBe" && (actual.compound() || expected.compound()) {
        return Some(false);
    }
    Some(actual == expected)
}

pub(super) fn same_completed_payload(before: &str, after: &str) -> Option<bool> {
    Some(literal(before)? == literal(after)?)
}

pub(super) fn truthy(text: &str) -> Option<bool> {
    Some(match literal(text)? {
        Literal::Null => false,
        Literal::Bool(value) => value,
        Literal::Number(bits) => f64::from_bits(bits) != 0.0,
        Literal::String(value) => !value.is_empty(),
        Literal::Object(_) => true,
    })
}

pub(super) fn is_literal(expression: &Expression<'_>) -> bool {
    literal_expression(expression, 0).is_some()
}

fn literal(text: &str) -> Option<Literal> {
    if text.len() > 8192 {
        return None;
    }
    let source = format!("({text})");
    parse_on_worker(
        Path::new("effect-literal.ts"),
        &source,
        |_, source, allocator| {
            let parsed = Parser::new(allocator, source, SourceType::ts()).parse();
            if parsed.panicked || !parsed.errors.is_empty() || parsed.program.body.len() != 1 {
                return None;
            }
            let Statement::ExpressionStatement(statement) = parsed.program.body.first()? else {
                return None;
            };
            literal_expression(&statement.expression, 0)
        },
    )
    .ok()
    .flatten()
}

fn literal_expression(expression: &Expression<'_>, depth: usize) -> Option<Literal> {
    if depth > 16 {
        return None;
    }
    match expression.get_inner_expression() {
        Expression::NullLiteral(_) => Some(Literal::Null),
        Expression::BooleanLiteral(value) => Some(Literal::Bool(value.value)),
        Expression::StringLiteral(value) => Some(Literal::String(value.value.to_string())),
        Expression::NumericLiteral(value) if value.value.is_finite() => {
            Some(Literal::Number(value.value.to_bits()))
        }
        Expression::UnaryExpression(unary) => {
            let Literal::Number(bits) = literal_expression(&unary.argument, depth + 1)? else {
                return None;
            };
            let number = match unary.operator {
                UnaryOperator::UnaryNegation => -f64::from_bits(bits),
                UnaryOperator::UnaryPlus => f64::from_bits(bits),
                _ => return None,
            };
            number
                .is_finite()
                .then_some(Literal::Number(number.to_bits()))
        }
        Expression::ObjectExpression(object) => {
            let mut fields = BTreeMap::new();
            for property in &object.properties {
                let ObjectPropertyKind::ObjectProperty(property) = property else {
                    return None;
                };
                if property.computed || property.method || property.shorthand {
                    return None;
                }
                let key = property.key.static_name()?.to_string();
                if key == "__proto__" || fields.contains_key(&key) {
                    return None;
                }
                fields.insert(key, literal_expression(&property.value, depth + 1)?);
            }
            Some(Literal::Object(fields))
        }
        _ => None,
    }
}

pub(super) fn evaluate(
    file: &Path,
    expression: &str,
    parameters: &[String],
    arguments: &[String],
) -> Option<String> {
    if parameters.len() != arguments.len()
        || parameters.len() > 16
        || expression.len() > 8192
        || arguments.iter().any(|argument| argument.len() > 8192)
    {
        return None;
    }
    let source = format!("({expression})");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &source, source_type_for(file)).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return None;
    }
    let Statement::ExpressionStatement(statement) = parsed.program.body.first()? else {
        return None;
    };
    if literal_value(&statement.expression) {
        return Some(expression.to_owned());
    }
    super::super::literal_eval::evaluate_literal_expression(file, expression, parameters, arguments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_literals_preserve_exact_assertion_boundaries() {
        for (actual, expected, matcher, outcome) in [
            ("0x29", "41", "toBe", true),
            ("-41.0", "-41", "toStrictEqual", true),
            ("-0", "0", "toBe", false),
            ("'\\x61'", "\"a\"", "toEqual", true),
            ("1", "'1'", "toBe", false),
            ("true", "1", "toEqual", false),
            ("{ a: 1, b: null }", "{ b: null, a: 1.0 }", "toEqual", true),
            ("{ a: 1 }", "{ a: 1 }", "toBe", false),
        ] {
            assert_eq!(
                exact_assertion_accepts(actual, expected, matcher),
                Some(outcome),
                "{actual} {matcher} {expected}"
            );
        }
        for unsupported in [
            "1e999",
            "[1]",
            "{ a: 1, a: 1 }",
            "{ ['a']: 1 }",
            "{ __proto__: null }",
            "{ a }",
            "{ a() { return 1; } }",
        ] {
            assert_eq!(
                exact_assertion_accepts(unsupported, "0", "toEqual"),
                None,
                "{unsupported}"
            );
        }
        assert_eq!(exact_assertion_accepts("1", "1", "toContain"), None);
        assert_eq!(
            same_completed_payload("{ a: -1 }", "{ a: -1.0 }"),
            Some(true)
        );
        assert_eq!(same_completed_payload("-0", "0"), Some(false));
        let deep = (0..17).fold("0".to_owned(), |inner, _| format!("{{ a: {inner} }}"));
        assert_eq!(same_completed_payload(&deep, &deep), None);
        let large = format!("'{}'", "x".repeat(8192));
        assert_eq!(same_completed_payload(&large, &large), None);
    }
}
