//! Whether an error the owner throws leaves the checked call unread.
//!
//! `expect(() => f(1)).not.toThrow()` passes on both versions of an edit to a
//! thrown error only when nothing between the `throw` and the check catches
//! it. A `catch` that compares the message can swallow the old error and let
//! the new one through, so such a check does see the edit:
//!
//! ```ts
//! try { if (n < 0) throw new Error("bad"); }
//! catch (e) { if (e.message !== "bad") throw e; }
//! ```
//!
//! The reading is syntax-only and fails closed. The owner must be one plain
//! function without a `try`, a promise handler or a nested function, and the
//! checked callback must do nothing but call it by name, with arguments that
//! run no other code. Anything else, methods included, stays unproved.

use super::parse::parse_on_worker;
use super::source_type_for;
use super::{TypeScriptAssertion, TypeScriptOwner};
use oxc_ast::ast::{
    ArrowFunctionExpression, CallExpression, Class, Expression, Function, NewExpression, Program,
    Statement, StaticMemberExpression, TaggedTemplateExpression, TryStatement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_syntax::scope::ScopeFlags;
use std::path::Path;

/// The checked callback calls the owner directly and the owner catches
/// nothing, so its error reaches the check as thrown.
pub(crate) fn owner_error_reaches_check(
    owner: &TypeScriptOwner,
    test_file: &Path,
    assertion: &TypeScriptAssertion,
) -> bool {
    let (Some(source), Some(checked)) = (
        owner.source_text.as_deref(),
        assertion.observed_expression.as_deref(),
    ) else {
        return false;
    };
    owner_catches_nothing(&owner.file, source) && only_calls(test_file, checked, &owner.name)
}

/// Parse `source` and ask `read`; `false` when it does not parse.
fn parsed(
    file: &Path,
    source: &str,
    read: impl for<'a> Fn(&Program<'a>) -> bool + Send + 'static,
) -> bool {
    parse_on_worker(file, source, move |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        ret.errors.is_empty() && read(&ret.program)
    })
    .unwrap_or(false)
}

fn owner_catches_nothing(file: &Path, source: &str) -> bool {
    parsed(file, source, |program| {
        let mut found = CodeShape::default();
        found.visit_program(program);
        found.functions == 1 && !found.may_catch
    })
}

fn only_calls(file: &Path, checked: &str, owner_name: &str) -> bool {
    let owner_name = owner_name.to_string();
    parsed(file, &format!("({checked});"), move |program| {
        let [Statement::ExpressionStatement(statement)] = program.body.as_slice() else {
            return false;
        };
        match statement.expression.without_parentheses() {
            Expression::ArrowFunctionExpression(arrow) => {
                statements_only_call(&arrow.body.statements, &owner_name)
            }
            Expression::FunctionExpression(function) => function
                .body
                .as_ref()
                .is_some_and(|body| statements_only_call(&body.statements, &owner_name)),
            value => is_plain_call(value, &owner_name),
        }
    })
}

fn statements_only_call(statements: &[Statement<'_>], owner_name: &str) -> bool {
    !statements.is_empty()
        && statements.iter().all(|statement| match statement {
            Statement::ExpressionStatement(statement) => {
                is_plain_call(&statement.expression, owner_name)
            }
            Statement::ReturnStatement(statement) => statement
                .argument
                .as_ref()
                .is_some_and(|value| is_plain_call(value, owner_name)),
            _ => false,
        })
}

/// `owner(args)`, also awaited, whose arguments run no other code.
fn is_plain_call(value: &Expression<'_>, owner_name: &str) -> bool {
    match value.without_parentheses() {
        Expression::AwaitExpression(awaited) => is_plain_call(&awaited.argument, owner_name),
        Expression::CallExpression(call) => {
            let mut arguments = CodeShape::default();
            for argument in &call.arguments {
                arguments.visit_argument(argument);
            }
            matches!(
                call.callee.without_parentheses(),
                Expression::Identifier(callee) if callee.name == owner_name
            ) && arguments.functions == 0
                && arguments.calls == 0
        }
        _ => false,
    }
}

/// What a piece of code holds that can stand between a throw and its caller.
#[derive(Default)]
struct CodeShape {
    functions: usize,
    calls: usize,
    may_catch: bool,
}

impl<'a> Visit<'a> for CodeShape {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.functions += 1;
        walk::walk_function(self, function, flags);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.functions += 1;
        walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        self.may_catch = true;
        walk::walk_class(self, class);
    }

    fn visit_try_statement(&mut self, statement: &TryStatement<'a>) {
        self.may_catch = true;
        walk::walk_try_statement(self, statement);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if matches!(member.property.name.as_str(), "catch" | "then" | "finally") {
            self.may_catch = true;
        }
        walk::walk_static_member_expression(self, member);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.calls += 1;
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, call: &NewExpression<'a>) {
        self.calls += 1;
        walk::walk_new_expression(self, call);
    }

    fn visit_tagged_template_expression(&mut self, call: &TaggedTemplateExpression<'a>) {
        self.calls += 1;
        walk::walk_tagged_template_expression(self, call);
    }
}

#[cfg(test)]
mod tests;
