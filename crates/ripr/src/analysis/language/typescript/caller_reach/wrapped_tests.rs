//! Tests that a file registers through a function of its own.
//!
//! ```js
//! whenAccept('text/html', function () {
//!   it('returns it', function () { assert.equal(this.negotiator.type(), ..) })
//! })
//! function whenAccept(accept, func) {
//!   describe('when ' + accept, function () { before(..); func() })
//! }
//! ```
//!
//! The related-test graph reads no test in the callback of a function it does
//! not know, so a file with only such tests looked like one without any.

use super::{callee_chain, function_of, test_body_kind};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;
use std::collections::BTreeSet;

/// Whether the file hands a test to a function of its own that opens a suite
/// and runs what it is given.
pub(super) fn registers_through_a_wrapper(program: &Program<'_>) -> bool {
    let mut wrappers = BTreeSet::new();
    for statement in &program.body {
        match statement {
            Statement::FunctionDeclaration(function) => {
                if let (Some(id), Some(body)) = (&function.id, &function.body)
                    && opens_a_suite(&function.params, body)
                {
                    wrappers.insert(id.name.as_str());
                }
            }
            Statement::VariableDeclaration(variables) => {
                for declarator in &variables.declarations {
                    let taken = match &declarator.init {
                        Some(Expression::ArrowFunctionExpression(it)) => {
                            Some((&it.params, &it.body))
                        }
                        Some(Expression::FunctionExpression(it)) => {
                            it.body.as_ref().map(|body| (&it.params, body))
                        }
                        _ => None,
                    };
                    if let (Some(id), Some((params, body))) =
                        (declarator.id.get_binding_identifier(), taken)
                        && opens_a_suite(params, body)
                    {
                        wrappers.insert(id.name.as_str());
                    }
                }
            }
            _ => {}
        }
    }
    if wrappers.is_empty() {
        return false;
    }
    let mut handed = Handed {
        wrappers,
        within: false,
        found: false,
    };
    handed.visit_program(program);
    handed.found
}

/// Whether the body calls `describe(..)` and one of its parameters, or hands
/// the parameter to `describe`.
fn opens_a_suite(params: &FormalParameters<'_>, body: &FunctionBody<'_>) -> bool {
    let mut wrapper = Wrapper {
        params: (params.items.iter())
            .filter_map(|it| it.pattern.get_binding_identifier())
            .map(|it| it.name.as_str())
            .collect(),
        suite: false,
        runs: false,
    };
    wrapper.visit_function_body(body);
    wrapper.suite && wrapper.runs
}

struct Wrapper<'n> {
    params: BTreeSet<&'n str>,
    suite: bool,
    runs: bool,
}

impl<'a> Visit<'a> for Wrapper<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::Identifier(name) = &call.callee {
            self.runs |= self.params.contains(name.name.as_str());
            if matches!(name.name.as_str(), "describe" | "suite" | "context") {
                self.suite = true;
                self.runs |= call.arguments.iter().skip(1).any(|argument| {
                    matches!(argument, Argument::Identifier(it)
                        if self.params.contains(it.name.as_str()))
                });
            }
        }
        walk::walk_call_expression(self, call);
    }
}

struct Handed<'n> {
    wrappers: BTreeSet<&'n str>,
    /// Reading a function that a wrapper is given.
    within: bool,
    found: bool,
}

impl<'a> Visit<'a> for Handed<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let wraps = matches!(&call.callee, Expression::Identifier(name)
            if self.wrappers.contains(name.name.as_str()));
        if self.within
            && let Some((names, _)) = callee_chain(&call.callee)
        {
            let mut arguments = call.arguments.iter();
            self.found |= arguments.any(|it| test_body_kind(&names, it).is_some());
        }
        for argument in &call.arguments {
            let around = self.within;
            self.within |= wraps && function_of(argument).is_some();
            self.visit_argument(argument);
            self.within = around;
        }
        self.visit_expression(&call.callee);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if !self.found {
            walk::walk_function(self, function, flags);
        }
    }
}
