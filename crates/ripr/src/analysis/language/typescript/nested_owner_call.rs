//! Nested invocations in the original selected assertion. This syntax check
//! supports a refusal only. It does not establish either call's signature.

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

pub(crate) enum NestedOwnerIdentity<'a> {
    /// Repeated callee spelling, including a bare import alias.
    Spelling(Option<&'a str>),
    /// Only names the selected test's relation resolves to this owner.
    Selected(&'a [&'a str]),
}

pub(crate) fn nested_owner_call(
    observed: &str,
    identity: NestedOwnerIdentity<'_>,
) -> Result<Option<String>, ()> {
    let allocator = Allocator::default();
    let expression = Parser::new(&allocator, observed, SourceType::ts())
        .parse_expression()
        .map_err(|_| ())?;
    Ok(parsed_nested_owner_callee(&expression, &identity))
}

fn parsed_nested_owner_callee(
    observed: &oxc_ast::ast::Expression<'_>,
    identity: &NestedOwnerIdentity<'_>,
) -> Option<String> {
    use oxc_ast::ast::{ArrowFunctionExpression, CallExpression, Expression, Function};
    use oxc_ast_visit::{Visit, walk};
    use oxc_syntax::scope::ScopeFlags;

    fn callee_spelling(expression: &Expression<'_>) -> Option<String> {
        match expression.get_inner_expression() {
            Expression::Identifier(identifier) => Some(identifier.name.to_string()),
            Expression::StaticMemberExpression(member) => Some(format!(
                "{}.{}",
                callee_spelling(&member.object)?,
                member.property.name
            )),
            _ => None,
        }
    }

    struct NestedCall<'s> {
        matches: &'s dyn Fn(&str) -> bool,
        found: bool,
    }

    impl<'a> Visit<'a> for NestedCall<'_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            self.found |= callee_spelling(&call.callee)
                .as_deref()
                .is_some_and(self.matches);
            if self.found {
                return;
            }
            // A function expression used directly as a callee runs now.
            // Merely constructing a function value (also inside an object or
            // array) leaves its body and parameter initializers deferred.
            match call.callee.get_inner_expression() {
                Expression::ArrowFunctionExpression(arrow) => {
                    walk::walk_arrow_function_expression(self, arrow);
                }
                Expression::FunctionExpression(function) if !function.generator => {
                    walk::walk_function(self, function, ScopeFlags::Function);
                }
                _ => {}
            }
            if !self.found {
                walk::walk_call_expression(self, call);
            }
        }

        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}

        fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}
    }

    fn calls_nested(call: &CallExpression<'_>, matches: impl Fn(&str) -> bool) -> bool {
        let mut nested = NestedCall {
            matches: &matches,
            found: false,
        };
        for argument in &call.arguments {
            nested.visit_argument(argument);
            if nested.found {
                return true;
            }
        }
        false
    }

    let Expression::CallExpression(outer) = observed.get_inner_expression() else {
        return None;
    };
    let callee = callee_spelling(&outer.callee)?;
    let is_owner = |callee: &str| match identity {
        NestedOwnerIdentity::Spelling(owner) => owner.is_some_and(|owner| {
            !owner.trim().is_empty() && callee.rsplit('.').next() == Some(owner.trim())
        }),
        NestedOwnerIdentity::Selected(names) => names.contains(&callee),
    };
    let repeats = |call: &CallExpression<'_>, callee: &str| {
        calls_nested(call, |inner| match identity {
            NestedOwnerIdentity::Spelling(_) => inner == callee,
            NestedOwnerIdentity::Selected(_) => is_owner(inner),
        })
    };
    let spelling_only = matches!(identity, NestedOwnerIdentity::Spelling(_));
    if is_owner(&callee) || (spelling_only && !callee.contains('.')) {
        if repeats(outer, &callee) {
            return Some(callee);
        }
        if is_owner(&callee) {
            return None;
        }
    }
    // Only a direct argument of the wrapper can supply the borrowed call.
    // Without binding evidence, restrict an unknown bare alias to qualified
    // wrappers so an alias's unrelated nested helper stays eligible.
    let qualified_wrapper = callee.contains('.');
    outer.arguments.iter().find_map(|argument| {
        let Expression::CallExpression(inner) = argument.as_expression()?.get_inner_expression()
        else {
            return None;
        };
        let callee = callee_spelling(&inner.callee)?;
        let borrowed =
            is_owner(&callee) || (spelling_only && qualified_wrapper && !callee.contains('.'));
        (borrowed && repeats(inner, &callee)).then_some(callee)
    })
}
