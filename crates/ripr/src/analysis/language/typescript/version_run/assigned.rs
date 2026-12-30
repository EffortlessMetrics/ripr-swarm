//! An owner written as an assignment to the module's CommonJS value (#22779):
//! `exports.up = function (n) {`, `module.exports.up = (n) => {`,
//! `module.exports = function (n) {`.

use super::*;
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;

/// The name the function is followed under. Code cannot spell it, so a plain
/// `up` in the file, which is not the export, never reads as it.
pub(super) const ASSIGNED: &str = "module.exports=";

/// The one function the file assigns to the export that `name` stands for.
/// `None` when anything else in the file could give that export another value.
pub(super) fn assigned_function<'a>(program: &'a Program<'a>, name: &str) -> Option<Binding<'a>> {
    let mut found = None;
    for statement in &program.body {
        let Statement::ExpressionStatement(statement) = statement else {
            continue;
        };
        let Expression::AssignmentExpression(assign) = &statement.expression else {
            continue;
        };
        let Some(slot) = slot_of(&assign.left) else {
            continue;
        };
        let value = unwrapped(&assign.right);
        let is_owner = match (slot, value) {
            (Slot::Member(member), _) => member == name,
            (Slot::Whole, Expression::FunctionExpression(function)) => {
                function
                    .id
                    .as_ref()
                    .map_or("default", |id| id.name.as_str())
                    == name
            }
            (Slot::Whole, _) => name == "default",
        };
        if !is_owner {
            continue;
        }
        let binding = match value {
            Expression::FunctionExpression(function) => Binding::Function(function),
            Expression::ArrowFunctionExpression(_) => Binding::Pending(&assign.right),
            _ => return None,
        };
        if assign.operator != AssignmentOperator::Assign || found.replace((slot, binding)).is_some()
        {
            return None;
        }
    }
    let (slot, binding) = found?;
    let mut uses = Uses {
        slot,
        writes: 0,
        unread: false,
        functions: 0,
    };
    uses.visit_program(program);
    (uses.writes == 1 && !uses.unread).then_some(binding)
}

#[derive(Clone, Copy, PartialEq)]
enum Slot<'a> {
    /// `module.exports`
    Whole,
    /// `exports.up`, `module.exports.up`
    Member(&'a str),
}

fn is_module_exports(member: &StaticMemberExpression<'_>) -> bool {
    member.property.name == "exports" && member.object.is_specific_id("module")
}

fn member_of_exports<'a>(member: &StaticMemberExpression<'a>) -> Option<&'a str> {
    let of_exports = match &member.object {
        Expression::Identifier(object) => object.name == "exports",
        Expression::StaticMemberExpression(object) => is_module_exports(object),
        _ => false,
    };
    of_exports.then(|| member.property.name.as_str())
}

fn slot_of<'a>(target: &AssignmentTarget<'a>) -> Option<Slot<'a>> {
    let AssignmentTarget::StaticMemberExpression(target) = target else {
        return None;
    };
    if is_module_exports(target) {
        return Some(Slot::Whole);
    }
    member_of_exports(target).map(Slot::Member)
}

/// Every mention of `exports` and `module` in the file.
struct Uses<'a> {
    slot: Slot<'a>,
    /// Assignments to the owner's export, at any depth.
    writes: usize,
    /// A use that could write the export in a way this reader does not see.
    unread: bool,
    /// How many `function`s and classes, which bring their own `this`, are
    /// around the visited place. Outside them `this` is `module.exports`.
    functions: usize,
}

impl<'a> Visit<'a> for Uses<'a> {
    fn visit_assignment_expression(&mut self, assign: &AssignmentExpression<'a>) {
        match slot_of(&assign.left) {
            Some(slot) => {
                if slot == self.slot {
                    self.writes += 1;
                } else if slot == Slot::Whole {
                    // The object that carries the member is replaced.
                    self.unread = true;
                }
                self.visit_expression(&assign.right);
            }
            None => walk::walk_assignment_expression(self, assign),
        }
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        // `exports.other` reads a member. `exports.up.x` may write to the
        // function itself, which keeps its body.
        if member_of_exports(member).is_none() {
            walk::walk_static_member_expression(self, member);
        }
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        // `delete`, `++` and patterns that write `exports.up`.
        if let SimpleAssignmentTarget::StaticMemberExpression(member) = target
            && (is_module_exports(member) || member_of_exports(member).is_some())
        {
            self.unread = true;
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator == UnaryOperator::Delete {
            self.unread = true;
        }
        walk::walk_unary_expression(self, unary);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.functions += 1;
        walk::walk_function(self, function, flags);
        self.functions -= 1;
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        self.functions += 1;
        walk::walk_class(self, class);
        self.functions -= 1;
    }

    fn visit_this_expression(&mut self, _: &ThisExpression) {
        self.unread |= self.functions == 0;
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        if matches!(name.name.as_str(), "exports" | "module") {
            self.unread = true;
        }
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        if matches!(name.name.as_str(), "exports" | "module") {
            self.unread = true;
        }
    }
}
