//! #21589: whether the old argument of a thrown error is a call that is seen to
//! throw an error of its own, so that the edit changes which error is thrown.
//!
//! Only a function of the same file is read. A call of anything else (a
//! built-in method, an import, a name the file binds more than once) is not
//! seen to throw: crediting a test that cannot notice the edit costs more than
//! missing a rare test that can.

use super::argument_reads::unwrapped;
use super::*;
use oxc_ast::ast::{
    BindingIdentifier, BindingPattern, FunctionBody, Program, ThrowStatement, VariableDeclarator,
};

/// A function called by its bare name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CalledFunction {
    name: String,
    awaited: bool,
}

impl CalledFunction {
    /// The function whose result is the whole of `argument`.
    pub(super) fn of(argument: &Expression<'_>) -> Option<Self> {
        let (call, awaited) = match unwrapped(argument) {
            Expression::AwaitExpression(wait) => (unwrapped(&wait.argument), true),
            other => (other, false),
        };
        let Expression::CallExpression(call) = call else {
            return None;
        };
        Self::called(call, awaited)
    }

    /// The function `call` calls by its bare name.
    pub(super) fn called(call: &CallExpression<'_>, awaited: bool) -> Option<Self> {
        let Expression::Identifier(callee) = &call.callee else {
            return None;
        };
        (!call.optional).then(|| Self {
            name: callee.name.to_string(),
            awaited,
        })
    }
}

/// Whether `call` names the one binding of that name in the file, and it is a
/// function with a `throw` that leaves it.
pub(super) fn calls_a_throwing_function(program: &Program<'_>, call: &CalledFunction) -> bool {
    let mut reader = NamedFunction {
        call,
        bindings: 0,
        throws: false,
    };
    reader.visit_program(program);
    reader.bindings == 1 && reader.throws
}

struct NamedFunction<'c> {
    call: &'c CalledFunction,
    bindings: usize,
    throws: bool,
}

impl NamedFunction<'_> {
    fn read(&mut self, body: Option<&FunctionBody<'_>>, is_async: bool, generator: bool) {
        // An `async` function rejects, which reaches the argument only through
        // `await`; a generator runs nothing until it is iterated.
        if generator || (is_async && !self.call.awaited) {
            return;
        }
        let Some(body) = body else {
            return;
        };
        let mut leaves = ThrowLeaves(false);
        leaves.visit_function_body(body);
        self.throws |= leaves.0;
    }
}

impl<'a> Visit<'a> for NamedFunction<'_> {
    fn visit_binding_identifier(&mut self, binding: &BindingIdentifier<'a>) {
        if binding.name == self.call.name.as_str() {
            self.bindings += 1;
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if function.is_declaration()
            && function
                .id
                .as_ref()
                .is_some_and(|id| id.name == self.call.name.as_str())
        {
            self.read(
                function.body.as_deref(),
                function.r#async,
                function.generator,
            );
        }
        walk::walk_function(self, function, flags);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if declarator.kind.is_const()
            && let BindingPattern::BindingIdentifier(id) = &declarator.id
            && id.name == self.call.name.as_str()
        {
            match declarator.init.as_ref().map(unwrapped) {
                Some(Expression::ArrowFunctionExpression(arrow)) => {
                    self.read(Some(&arrow.body), arrow.r#async, false);
                }
                Some(Expression::FunctionExpression(function)) => self.read(
                    function.body.as_deref(),
                    function.r#async,
                    function.generator,
                ),
                _ => {}
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }
}

/// A `throw` that no handler of the same body catches.
struct ThrowLeaves(bool);

impl<'a> Visit<'a> for ThrowLeaves {
    fn visit_throw_statement(&mut self, _: &ThrowStatement<'a>) {
        self.0 = true;
    }

    fn visit_try_statement(&mut self, statement: &TryStatement<'a>) {
        match &statement.handler {
            Some(handler) => self.visit_catch_clause(handler),
            None => self.visit_block_statement(&statement.block),
        }
        if let Some(finalizer) = &statement.finalizer {
            self.visit_block_statement(finalizer);
        }
    }

    fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}

    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}

    fn visit_class(&mut self, _: &Class<'a>) {}
}
