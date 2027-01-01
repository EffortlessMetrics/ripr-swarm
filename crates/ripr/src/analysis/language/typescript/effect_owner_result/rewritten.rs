//! A result the test itself rewrites before it asserts on it (#21124).
//!
//! `const got = build("x"); got[0] = "x"; expect(got).toStrictEqual(["x"])`
//! still asserts on what the owner returned, plus values the test wrote.
//! Neither is a side channel for the changed effect. A rewrite that brings in
//! another value (`got.push(...log)`) can carry the effect, so it keeps the
//! reading it had.

use super::*;
use oxc_ast::ast::{BindingIdentifier, IdentifierReference, Program};

/// `true` when `name` is bound once, to an owner call, and every other value
/// that reaches it is written in the test.
pub(super) fn holds_a_rewritten_owner_result(
    program: &Program<'_>,
    name: &str,
    owners: &[String],
) -> bool {
    let mut uses = Uses {
        name,
        owners,
        bound: 0,
        from_owner: false,
        foreign: false,
        helpers: Vec::new(),
    };
    uses.visit_program(program);
    uses.bound == 1
        && uses.from_owner
        && !uses.foreign
        && uses
            .helpers
            .iter()
            .all(|helper| helper_reads_only_its_input(program, helper))
}

struct Uses<'n> {
    name: &'n str,
    owners: &'n [String],
    bound: usize,
    from_owner: bool,
    /// A value from somewhere else is written into the result.
    foreign: bool,
    /// Functions the result is passed to.
    helpers: Vec<String>,
}

impl Uses<'_> {
    fn is_result(&self, expression: &Expression<'_>) -> bool {
        matches!(unwrapped(expression), Expression::Identifier(id) if id.name == self.name)
    }

    /// Reads what an expression written into the result names.
    fn written(&mut self, visit: impl FnOnce(&mut Names)) {
        let mut names = Names::default();
        visit(&mut names);
        self.foreign |= names
            .free()
            .any(|read| read != self.name && read != "undefined");
    }
}

impl<'a> Visit<'a> for Uses<'_> {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        let binds = declarator
            .id
            .get_binding_identifiers()
            .iter()
            .any(|id| id.name == self.name);
        if binds {
            self.bound += 1;
            let mut init = declarator.init.as_ref().map(unwrapped);
            while let Some(Expression::AwaitExpression(awaited)) = init {
                init = Some(unwrapped(&awaited.argument));
            }
            self.from_owner = matches!(declarator.id, BindingPattern::BindingIdentifier(_))
                && matches!(init, Some(Expression::CallExpression(call))
                    if call_is_owner_call(call, self.owners));
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_formal_parameter(&mut self, parameter: &FormalParameter<'a>) {
        let shadows = parameter
            .pattern
            .get_binding_identifiers()
            .iter()
            .any(|id| id.name == self.name);
        self.bound += usize::from(shadows);
        walk::walk_formal_parameter(self, parameter);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        let mut names = Names::default();
        names.visit_assignment_target(&assignment.left);
        if names.read.iter().any(|read| read == self.name) {
            // `got = other` is another binding of the name.
            self.foreign |= assignment.left.as_member_expression().is_none();
            self.written(|names| {
                names.visit_assignment_target(&assignment.left);
                names.visit_expression(&assignment.right);
            });
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let through_member = call
            .callee
            .as_member_expression()
            .is_some_and(|member| member_root(member.object()) == Some(self.name));
        let passed = call.arguments.iter().any(|argument| {
            argument
                .as_expression()
                .is_some_and(|argument| self.is_result(argument))
        });
        if through_member {
            self.written(|names| {
                for argument in &call.arguments {
                    names.visit_argument(argument);
                }
            });
        } else if passed {
            match unwrapped(&call.callee) {
                // The assertion itself.
                Expression::Identifier(callee) if callee.name == "expect" => {}
                Expression::Identifier(callee) => {
                    self.helpers.push(callee.name.to_string());
                    self.written(|names| {
                        for argument in &call.arguments {
                            names.visit_argument(argument);
                        }
                    });
                }
                callee => {
                    let library = callee
                        .as_member_expression()
                        .and_then(|member| member_root(member.object()))
                        .is_some_and(|root| matches!(root, "Object" | "assert"));
                    self.foreign |= !library;
                    self.written(|names| {
                        for argument in &call.arguments {
                            names.visit_argument(argument);
                        }
                    });
                }
            }
        }
        walk::walk_call_expression(self, call);
    }
}

/// The names an expression reads and the ones it binds itself.
#[derive(Default)]
struct Names {
    read: Vec<String>,
    bound: Vec<String>,
}

impl Names {
    fn free(&self) -> impl Iterator<Item = &str> {
        self.read
            .iter()
            .filter(|read| !self.bound.contains(read))
            .map(String::as_str)
    }
}

impl<'a> Visit<'a> for Names {
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.read.push(id.name.to_string());
    }

    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.bound.push(id.name.to_string());
    }
}

/// `const fix = (x) => { x[0] = "x"; }`: declared once in the test, and
/// naming nothing it does not bind.
fn helper_reads_only_its_input(program: &Program<'_>, helper: &str) -> bool {
    let mut found = Helper {
        name: helper,
        declared: 0,
        closed: false,
    };
    found.visit_program(program);
    found.declared == 1 && found.closed
}

struct Helper<'n> {
    name: &'n str,
    declared: usize,
    closed: bool,
}

impl<'a> Visit<'a> for Helper<'_> {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if matches!(&declarator.id, BindingPattern::BindingIdentifier(id) if id.name == self.name) {
            self.declared += 1;
            let mut names = Names::default();
            if let Some(init) = &declarator.init {
                names.visit_expression(init);
                self.closed = matches!(
                    unwrapped(init),
                    Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
                ) && names.free().next().is_none();
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if function.id.as_ref().is_some_and(|id| id.name == self.name) {
            self.declared += 1;
            let mut names = Names::default();
            names.visit_function(function, flags);
            self.closed = names.free().next().is_none();
        }
        walk::walk_function(self, function, flags);
    }
}
