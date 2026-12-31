//! Which arguments keep an expression from throwing (#21989).
//!
//! Where the owner catches a throw of the replaced return, the old version
//! may have run the `catch` for a tested input. It did not when the
//! expression cannot throw for that input. [`string_parameters`] answers for
//! the one kind of input a test shows in full: a string literal. It never
//! evaluates the expression.

use super::literal_arm_return_guard::OwnerReturns;
use super::pure_reads::READING_METHODS;
use super::*;
use oxc_ast::ast::{CallExpression, ChainElement, StaticMemberExpression};
use oxc_syntax::operator::{BinaryOperator, UnaryOperator};

/// The positions of the owner's parameters that must hold a string for `text`
/// not to throw. `None` when it may throw for strings too, or ripr cannot
/// tell.
pub(super) fn string_parameters(
    owner: &TypeScriptOwner,
    returns: &OwnerReturns,
    text: &str,
) -> Option<Vec<usize>> {
    let params = owner.params.clone();
    let read = super::parse::parse_on_worker(&owner.file, text, move |file, text, allocator| {
        let expression = Parser::new(allocator, text, super::source_type_for(file))
            .parse_expression()
            .ok()?;
        let mut strings = Strings {
            params,
            read: Vec::new(),
        };
        strings.value(&expression)?;
        Some(strings.read)
    })
    .ok()??;
    // A parameter bound again or written to may hold another value by then.
    read.iter()
        .all(|&at| {
            owner.params.get(at).is_some_and(|name| {
                returns.bound.iter().filter(|bound| *bound == name).count() == 1
            })
        })
        .then_some(read)
}

/// What an expression that did not throw gives.
#[derive(Clone, Copy, PartialEq)]
enum Given {
    String,
    /// Anything, `undefined` included: reading a member of it may throw.
    Other,
}

struct Strings {
    params: Vec<String>,
    /// The parameters read, by position.
    read: Vec<usize>,
}

impl Strings {
    /// `None` when evaluating `expression` may throw though every parameter
    /// it reads holds a string.
    fn value(&mut self, expression: &Expression<'_>) -> Option<Given> {
        match expression {
            Expression::Identifier(name) => {
                let at = self
                    .params
                    .iter()
                    .position(|param| name.name == param.as_str())?;
                if !self.read.contains(&at) {
                    self.read.push(at);
                }
                Some(Given::String)
            }
            Expression::StringLiteral(_) => Some(Given::String),
            Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::NumericLiteral(_) => Some(Given::Other),
            Expression::ParenthesizedExpression(inner) => self.value(&inner.expression),
            Expression::TSAsExpression(inner) => self.value(&inner.expression),
            Expression::TSNonNullExpression(inner) => self.value(&inner.expression),
            Expression::UnaryExpression(unary) => {
                self.value(&unary.argument)?;
                Some(if unary.operator == UnaryOperator::Typeof {
                    Given::String
                } else {
                    Given::Other
                })
            }
            Expression::BinaryExpression(binary) => {
                // Both throw for a right side that is a string.
                if matches!(
                    binary.operator,
                    BinaryOperator::In | BinaryOperator::Instanceof
                ) {
                    return None;
                }
                self.value(&binary.left)?;
                self.value(&binary.right)?;
                Some(Given::Other)
            }
            Expression::LogicalExpression(logical) => self.either(&logical.left, &logical.right),
            Expression::ConditionalExpression(choice) => {
                self.value(&choice.test)?;
                self.either(&choice.consequent, &choice.alternate)
            }
            Expression::StaticMemberExpression(member) => self.member(member),
            Expression::CallExpression(call) => self.call(call),
            Expression::ChainExpression(chain) => match &chain.expression {
                ChainElement::CallExpression(call) => self.call(call),
                ChainElement::StaticMemberExpression(member) => self.member(member),
                _ => None,
            },
            _ => None,
        }
    }

    fn either(&mut self, one: &Expression<'_>, other: &Expression<'_>) -> Option<Given> {
        let (one, other) = (self.value(one)?, self.value(other)?);
        Some(if one == other { one } else { Given::Other })
    }

    fn string(&mut self, expression: &Expression<'_>) -> Option<()> {
        (self.value(expression)? == Given::String).then_some(())
    }

    fn member(&mut self, member: &StaticMemberExpression<'_>) -> Option<Given> {
        self.string(&member.object)?;
        Some(Given::Other)
    }

    /// A reading method of a string, or `.test(...)` of a regex. Any other
    /// call may throw by itself.
    fn call(&mut self, call: &CallExpression<'_>) -> Option<Given> {
        let Expression::StaticMemberExpression(callee) = &call.callee else {
            return None;
        };
        for argument in &call.arguments {
            self.value(argument.as_expression()?)?;
        }
        let method = callee.property.name.as_str();
        if method == "test" {
            return match &callee.object {
                Expression::RegExpLiteral(_) => Some(Given::Other),
                // `only_reads_whole` holds the name to a module regex.
                Expression::Identifier(name)
                    if !self.params.iter().any(|param| name.name == param.as_str()) =>
                {
                    Some(Given::Other)
                }
                _ => None,
            };
        }
        // Strings have no `has`.
        if method == "has" || !READING_METHODS.contains(&method) {
            return None;
        }
        self.string(&callee.object)?;
        Some(match method {
            "startsWith" | "endsWith" | "includes" | "indexOf" => Given::Other,
            _ => Given::String,
        })
    }
}
