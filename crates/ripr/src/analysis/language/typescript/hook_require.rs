//! #17781: a test file's `let P;` that is only ever assigned one literal
//! `require()` (`beforeEach(() => { jest.resetModules(); P = require('../index'); })`)
//! holds that module wherever a test reads it, so `P.check(1)` calls the
//! module's `check` just as `const P = require('../index')` would.

use oxc_ast::ast::{AssignmentExpression, AssignmentOperator, AssignmentTarget, Statement};
use oxc_ast_visit::Visit;

/// The single literal `require()` source every write of `name` in the file
/// assigns, when there is at least one such write and no other kind of write
/// (`P = other`, `P += 1`, `P++`, `[P] = ...`, `({ P } = ...)` or a write
/// through a type wrapper). Any other write gives `None`, and so does any
/// second binding of `name` anywhere in the file (a parameter, an inner
/// declaration, a catch or function name): a write could then land on that
/// shadow and leave the top-level binding unset, so only a file whose one
/// binding of `name` is the top-level declaration links.
pub(super) fn hook_assigned_require_source(
    statements: &[Statement<'_>],
    name: &str,
) -> Option<String> {
    struct Writes<'n> {
        name: &'n str,
        source: Option<String>,
        refused: bool,
        wrapped: bool,
        bindings: usize,
    }
    impl<'a> Visit<'a> for Writes<'_> {
        fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
            if let AssignmentTarget::AssignmentTargetIdentifier(target) = &it.left
                && target.name == self.name
            {
                let source = (it.operator == AssignmentOperator::Assign)
                    .then(|| super::require_string_literal_source(&it.right))
                    .flatten();
                match (source, &self.source) {
                    (Some(source), None) => self.source = Some(source),
                    (Some(source), Some(seen)) if source == *seen => {}
                    _ => self.refused = true,
                }
                // The target is read here; only the value can hold more writes.
                self.visit_expression(&it.right);
                return;
            }
            oxc_ast_visit::walk::walk_assignment_expression(self, it);
        }

        fn visit_simple_assignment_target(
            &mut self,
            target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
        ) {
            use oxc_ast::ast::SimpleAssignmentTarget as Target;
            match target {
                Target::AssignmentTargetIdentifier(id) if id.name == self.name => {
                    self.refused = true;
                }
                Target::TSAsExpression(_)
                | Target::TSSatisfiesExpression(_)
                | Target::TSNonNullExpression(_)
                | Target::TSTypeAssertion(_) => {
                    let outer = std::mem::replace(&mut self.wrapped, true);
                    oxc_ast_visit::walk::walk_simple_assignment_target(self, target);
                    self.wrapped = outer;
                    return;
                }
                _ => {}
            }
            oxc_ast_visit::walk::walk_simple_assignment_target(self, target);
        }

        fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
            if id.name == self.name {
                self.bindings += 1;
            }
        }

        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            if self.wrapped && id.name == self.name {
                self.refused = true;
            }
        }

        fn visit_assignment_target_property_identifier(
            &mut self,
            property: &oxc_ast::ast::AssignmentTargetPropertyIdentifier<'a>,
        ) {
            if property.binding.name == self.name {
                self.refused = true;
            }
            oxc_ast_visit::walk::walk_assignment_target_property_identifier(self, property);
        }
    }
    let mut writes = Writes {
        name,
        source: None,
        refused: false,
        wrapped: false,
        bindings: 0,
    };
    for statement in statements {
        writes.visit_statement(statement);
    }
    if writes.refused || writes.bindings != 1 {
        None
    } else {
        writes.source
    }
}
