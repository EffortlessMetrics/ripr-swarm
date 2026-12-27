//! A synchronous value check on an inline function never runs its body (#19280).

use super::super::tests_extract::{identifier_written_strictly, runtime_expression};
use super::{
    TypeScriptAssertion, TypeScriptAssertionBindings, expect_assertion_chain,
    is_scalar_literal_argument,
};
use oxc_ast::ast::{Argument, BindingIdentifier, CallExpression, Expression, Program};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use std::collections::HashMap;
use std::ops::Range;

impl TypeScriptAssertionBindings {
    pub(crate) fn with_unused_callbacks(mut self, program: &Program<'_>, source: &str) -> Self {
        if self.registers_matchers
            || !source.contains("expect")
            || !(source.contains("=>") || source.contains("function"))
        {
            return self;
        }
        let mut callbacks = Callbacks::default();
        callbacks.visit_program(program);
        if !callbacks.needs_function.is_empty()
            && (callbacks.function_bound || identifier_written_strictly(source, "Function"))
        {
            for start in callbacks.needs_function {
                callbacks.ends.remove(&start);
            }
        }
        if !callbacks.ends.is_empty() {
            self.unused_callbacks = Some(callbacks.ends.into());
        }
        self
    }

    /// Match only assertions admitted by the runner and shadow checks. The
    /// offset distinguishes two assertions sharing a line. A function-object
    /// assertion cannot witness a separate call in the same test either.
    pub(crate) fn mask_unused_callbacks(
        &self,
        assertions: &mut Vec<TypeScriptAssertion>,
        body: Range<usize>,
        ranges: &mut Vec<Range<usize>>,
    ) {
        let Some(ends) = &self.unused_callbacks else {
            return;
        };
        assertions.retain(|assertion| {
            let Some(start) = assertion.observed_start else {
                return true;
            };
            let Some(&end) = ends.get(&start) else {
                return true;
            };
            // Expanded and referenced callbacks need not share a source
            // range with their registration. Keep an out-of-body assertion.
            let (start, end) = (start as usize, end as usize);
            if start < body.start || end > body.end || start >= end {
                return true;
            }
            ranges.push((start - body.start)..(end - body.start));
            false
        });
    }
}

#[derive(Default)]
struct Callbacks {
    ends: HashMap<u32, u32>,
    needs_function: Vec<u32>,
    function_bound: bool,
}

impl<'a> Visit<'a> for Callbacks {
    // A local Function could supply its own Symbol.hasInstance.
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.function_bound |= id.name == "Function";
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(member) = &call.callee
            && let Some((expect, None, _)) = expect_assertion_chain(&member.object)
            && let Some(argument) = expect.arguments.first().and_then(Argument::as_expression)
            && matches!(
                runtime_expression(argument),
                Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
            )
            && let Some(kind) = value_check(member.property.name.as_str(), &call.arguments)
        {
            let span = argument.span();
            self.ends.insert(span.start, span.end);
            if matches!(kind, ValueCheck::FunctionConstructor) {
                self.needs_function.push(span.start);
            }
        }
        walk::walk_call_expression(self, call);
    }
}

enum ValueCheck {
    Value,
    FunctionConstructor,
}

// Throw matchers and promise modifiers can invoke the function. A custom
// asymmetric matcher or Symbol.hasInstance can also run arbitrary code.
fn value_check(matcher: &str, arguments: &[Argument<'_>]) -> Option<ValueCheck> {
    match (matcher, arguments) {
        (
            "toBeTruthy" | "toBeFalsy" | "toBeDefined" | "toBeUndefined" | "toBeNull" | "toBeNaN",
            [],
        )
        | ("toBe" | "toHaveLength", [_]) => Some(ValueCheck::Value),
        ("toBeInstanceOf", [Argument::Identifier(name)]) if name.name == "Function" => {
            Some(ValueCheck::FunctionConstructor)
        }
        ("toEqual" | "toStrictEqual", [Argument::CallExpression(call)])
            if matches!(&call.callee, Expression::StaticMemberExpression(member)
                if member.property.name == "any" && matches!(&member.object, Expression::Identifier(id) if id.name == "expect"))
                && matches!(call.arguments.as_slice(), [Argument::Identifier(name)] if name.name == "Function") =>
        {
            Some(ValueCheck::FunctionConstructor)
        }
        ("toEqual" | "toStrictEqual", [value]) if is_scalar_literal_argument(value) => {
            Some(ValueCheck::Value)
        }
        _ => None,
    }
}
