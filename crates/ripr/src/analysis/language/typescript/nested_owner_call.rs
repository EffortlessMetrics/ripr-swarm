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
    Method {
        name: &'a str,
        receivers: &'a super::related_tests::MethodCallReceivers,
    },
}

pub(crate) fn nested_owner_call(
    observed: &str,
    identity: NestedOwnerIdentity<'_>,
) -> Result<Option<String>, Vec<impl std::error::Error + PartialEq>> {
    let allocator = Allocator::default();
    Parser::new(&allocator, observed, SourceType::ts())
        .parse_expression()
        .map(|expression| parsed_nested_owner_callee(&expression, &identity))
}

/// The callee and the text of each argument when `observed` is one whole call
/// without type arguments, `Some(None)` when it is another expression, and `None` when it does not parse. A comma in
/// a regular expression, a template or type arguments separates nothing.
pub(crate) fn whole_call(observed: &str) -> Option<Option<(String, Vec<String>)>> {
    use oxc_ast::ast::Expression;
    use oxc_span::GetSpan;

    // `parse_expression` rejects a top-level `await`.
    let wrapped = format!("async () => ({observed}\n)");
    [SourceType::ts(), SourceType::tsx()]
        .into_iter()
        .find_map(|source_type| {
            let allocator = Allocator::default();
            let parsed = Parser::new(&allocator, &wrapped, source_type)
                .parse_expression()
                .ok()?;
            let Expression::ArrowFunctionExpression(arrow) = &parsed else {
                return None;
            };
            if parsed.span().end as usize != wrapped.len() {
                return None;
            }
            // Only the parentheses of `wrapped` are left out.
            let Expression::ParenthesizedExpression(whole) = arrow.get_expression()? else {
                return None;
            };
            let call = match &whole.expression {
                Expression::CallExpression(call)
                    if !call.optional && call.type_arguments.is_none() =>
                {
                    call
                }
                _ => return Some(None),
            };
            let text = |span: oxc_span::Span| span.source_text(&wrapped).to_string();
            let arguments = call.arguments.iter().map(|argument| text(argument.span()));
            Some(Some((text(call.callee.span()), arguments.collect())))
        })
}

fn parsed_nested_owner_callee(
    observed: &oxc_ast::ast::Expression<'_>,
    identity: &NestedOwnerIdentity<'_>,
) -> Option<String> {
    use oxc_ast::ast::{
        ArrowFunctionExpression, CallExpression, ClassElement, Expression, Function, NewExpression,
    };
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
        matches: &'s dyn Fn(&Expression<'_>) -> bool,
        found: bool,
    }

    impl<'a> Visit<'a> for NestedCall<'_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            self.found |= (self.matches)(&call.callee);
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

        fn visit_class_element(&mut self, element: &ClassElement<'a>) {
            // Defining an instance field evaluates decorators and its key, but defers its value.
            let (decorators, key) = match element {
                ClassElement::PropertyDefinition(field) if !field.r#static => {
                    (&field.decorators, &field.key)
                }
                ClassElement::AccessorProperty(field) if !field.r#static => {
                    (&field.decorators, &field.key)
                }
                _ => return walk::walk_class_element(self, element),
            };
            self.visit_decorators(decorators);
            self.visit_property_key(key);
        }

        fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
            walk::walk_new_expression(self, new);
            let mut callee = new.callee.get_inner_expression();
            let mut inherited = false;
            while let Expression::ClassExpression(class) = callee {
                let explicit_derived = class.super_class.is_some()
                    && class.body.body.iter().any(|element| {
                        element.method_definition_kind()
                            == Some(oxc_ast::ast::MethodDefinitionKind::Constructor)
                    });
                // An inherited derived constructor can return before super() initializes its fields.
                // An ordinary base class initializes its fields before its constructor body.
                if inherited && explicit_derived {
                    break;
                }
                // Class definition work was already visited. Only instance values run here.
                for element in &class.body.body {
                    let value = match element {
                        ClassElement::PropertyDefinition(field) if !field.r#static => &field.value,
                        ClassElement::AccessorProperty(field) if !field.r#static => &field.value,
                        _ => continue,
                    };
                    if let Some(value) = value {
                        self.visit_expression(value);
                    }
                }
                if explicit_derived {
                    break;
                }
                let Some(base) = &class.super_class else {
                    break;
                };
                inherited = true;
                callee = base.get_inner_expression();
            }
        }

        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}

        fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}
    }

    fn calls_nested(
        call: &CallExpression<'_>,
        inspect_receiver: bool,
        matches: impl Fn(&Expression<'_>) -> bool,
    ) -> bool {
        let mut nested = NestedCall {
            matches: &matches,
            found: false,
        };
        // Constructing the method receiver evaluates its constructor arguments.
        if inspect_receiver {
            nested.visit_expression(&call.callee);
        }
        for argument in &call.arguments {
            nested.visit_argument(argument);
            if nested.found {
                return true;
            }
        }
        nested.found
    }

    let Expression::CallExpression(outer) = observed.get_inner_expression() else {
        return None;
    };
    let owner_callee = |expr: &Expression<'_>| -> Option<String> {
        match identity {
            NestedOwnerIdentity::Method { name, receivers } => {
                let Expression::StaticMemberExpression(member) = expr.get_inner_expression() else {
                    return None;
                };
                if member.property.name.as_str() != *name {
                    return None;
                }
                let (receiver, candidates) = match member.object.get_inner_expression() {
                    Expression::NewExpression(new) => (&new.callee, &receivers.constructors),
                    receiver => (receiver, &receivers.bound),
                };
                let receiver = callee_spelling(receiver)?;
                candidates.contains(&receiver).then(|| (*name).to_string())
            }
            NestedOwnerIdentity::Selected(names) => {
                callee_spelling(expr).filter(|callee| names.contains(&callee.as_str()))
            }
            NestedOwnerIdentity::Spelling(owner) => callee_spelling(expr).filter(|callee| {
                owner.is_some_and(|name| {
                    !name.trim().is_empty() && callee.rsplit('.').next() == Some(name.trim())
                })
            }),
        }
    };
    let repeats = |call: &CallExpression<'_>, callee: &str| {
        calls_nested(
            call,
            matches!(identity, NestedOwnerIdentity::Method { .. }),
            |inner| match identity {
                NestedOwnerIdentity::Spelling(_) => {
                    callee_spelling(inner).as_deref() == Some(callee)
                }
                _ => owner_callee(inner).is_some(),
            },
        )
    };
    if let Some(callee) = owner_callee(&outer.callee) {
        return repeats(outer, &callee).then_some(callee);
    }
    let callee = callee_spelling(&outer.callee)?;
    let spelling_only = matches!(identity, NestedOwnerIdentity::Spelling(_));
    if spelling_only && !callee.contains('.') && repeats(outer, &callee) {
        return Some(callee);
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
        let callee = owner_callee(&inner.callee).or_else(|| {
            callee_spelling(&inner.callee)
                .filter(|callee| spelling_only && qualified_wrapper && !callee.contains('.'))
        })?;
        repeats(inner, &callee).then_some(callee)
    })
}

#[cfg(test)]
mod tests;
