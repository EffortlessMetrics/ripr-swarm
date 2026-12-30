//! #21589: what the file does with an error class besides what its constructor
//! stores: whether anything is written to its prototype, and which functions
//! compute the values its constructor stores.

use super::argument_reads::unwrapped;
use super::throwing_call::CalledFunction;
use super::*;
use oxc_ast::ast::{AssignmentExpression, Program};

pub(super) struct ErrorClassUse<'n> {
    class: &'n str,
    /// `X.prototype.code = ..`, `X.prototype = ..`, or `Object.assign`,
    /// `Object.defineProperty` and the like with `X.prototype` as the target.
    /// Handing it over (`Object.setPrototypeOf(this, X.prototype)`) is no write.
    pub(super) writes_prototype: bool,
    /// The functions called for a value the constructor stores.
    pub(super) stored_calls: Vec<CalledFunction>,
}

impl<'n> ErrorClassUse<'n> {
    pub(super) fn read(program: &Program<'_>, class: &'n str) -> Self {
        let mut reader = Self {
            class,
            writes_prototype: false,
            stored_calls: Vec::new(),
        };
        reader.visit_program(program);
        reader
    }

    fn is_prototype(&self, expression: &Expression<'_>) -> bool {
        matches!(unwrapped(expression), Expression::StaticMemberExpression(member)
            if member.property.name == "prototype"
                && matches!(unwrapped(&member.object), Expression::Identifier(object) if object.name == self.class))
    }
}

impl<'a> Visit<'a> for ErrorClassUse<'_> {
    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        self.writes_prototype |= match &assignment.left {
            AssignmentTarget::StaticMemberExpression(member) => {
                self.is_prototype(&member.object)
                    || (member.property.name == "prototype"
                        && matches!(unwrapped(&member.object), Expression::Identifier(object) if object.name == self.class))
            }
            AssignmentTarget::ComputedMemberExpression(member) => self.is_prototype(&member.object),
            _ => false,
        };
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(callee) = &call.callee
            && matches!(&callee.object, Expression::Identifier(object) if matches!(object.name.as_str(), "Object" | "Reflect"))
            && matches!(
                callee.property.name.as_str(),
                "assign" | "defineProperty" | "defineProperties" | "set"
            )
            && let Some(target) = call
                .arguments
                .first()
                .and_then(|first| first.as_expression())
        {
            self.writes_prototype |= self.is_prototype(target);
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        if class.id.as_ref().is_some_and(|id| id.name == self.class) {
            for element in &class.body.body {
                if let ClassElement::MethodDefinition(method) = element
                    && method.kind == MethodDefinitionKind::Constructor
                    && let Some(body) = &method.value.body
                {
                    for statement in &body.statements {
                        if let Statement::ExpressionStatement(statement) = statement
                            && let Expression::AssignmentExpression(assignment) =
                                &statement.expression
                        {
                            StoredCalls(&mut self.stored_calls).visit_expression(&assignment.right);
                        }
                    }
                }
            }
        }
        walk::walk_class(self, class);
    }
}

/// The bare-name calls that run while a value is computed.
struct StoredCalls<'c>(&'c mut Vec<CalledFunction>);

impl<'a> Visit<'a> for StoredCalls<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.0.extend(CalledFunction::called(call, false));
        walk::walk_call_expression(self, call);
    }

    fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}

    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}

    fn visit_class(&mut self, _: &Class<'a>) {}
}
