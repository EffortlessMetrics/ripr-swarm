//! Direct, synchronous assertions on a named Vitest whole-row TestContext.
use super::*;
use oxc_ast::ast::{Argument, CallExpression};
use oxc_ast_visit::Visit;

/// Count actual references, including a context passed through a spread
/// (`{ ...ctx }`) or a spread operand that calls `ctx.skip()`. A member name
/// (`value.ctx`) and the parameter declaration itself are not references.
pub(super) fn reference_count(callback: &Argument<'_>, context: &str) -> usize {
    struct References<'s> {
        context: &'s str,
        count: usize,
    }

    impl<'a> Visit<'a> for References<'_> {
        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            if id.name.as_str() == self.context {
                self.count += 1;
            }
        }
    }

    let mut references = References { context, count: 0 };
    references.visit_argument(callback);
    references.count
}

/// A single top-level context equality matcher in an inline callback.
/// Any other use of its context is rejected by the caller's reference count.
pub(super) fn sole_matcher(callback: &Argument<'_>, context: &str) -> bool {
    let statements = match callback {
        Argument::ArrowFunctionExpression(arrow) if !arrow.r#async => &arrow.body.statements,
        Argument::FunctionExpression(function) if !function.generator && !function.r#async => {
            let Some(body) = &function.body else {
                return false;
            };
            &body.statements
        }
        _ => return false,
    };
    matches!(statements.as_slice(), [Statement::ExpressionStatement(statement)]
        if expect_call(&statement.expression, context).is_some())
}

/// Return the actual authenticated `ctx.expect(value)` call, so the ordinary
/// equality oracle classifies its value and matcher after row substitution.
pub(super) fn expect_call<'a, 'b>(
    expression: &'b Expression<'a>,
    context: &str,
) -> Option<&'b CallExpression<'a>> {
    let Expression::CallExpression(outer) = expression else {
        return None;
    };
    let Expression::StaticMemberExpression(matcher) = &outer.callee else {
        return None;
    };
    let Expression::CallExpression(expect) = &matcher.object else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &expect.callee else {
        return None;
    };
    let [Argument::CallExpression(subject)] = expect.arguments.as_slice() else {
        return None;
    };
    let [expected] = outer.arguments.as_slice() else {
        return None;
    };
    (!outer.optional && !matcher.optional && !expect.optional && !member.optional
        && !subject.optional && matches!(&subject.callee, Expression::Identifier(_))
        && !matches!(expected, Argument::SpreadElement(_))
        && matches!(matcher.property.name.as_str(), "toBe" | "toEqual" | "toStrictEqual")
        && member.property.name == "expect"
        && matches!(&member.object, Expression::Identifier(identifier) if identifier.name.as_str() == context))
        .then_some(expect)
}
