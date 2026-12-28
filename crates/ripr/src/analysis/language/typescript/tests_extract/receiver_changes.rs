//! Where a test file may give a variable another value, or put another method
//! on the object it holds (#22386):
//!
//! ```ts
//! beforeEach(() => {
//!   users = new Users(repo);
//!   init(users); // a read, `users` is still that object
//! });
//! ```
//!
//! The syntax tree tells a read of `users` from a write, so a word in a string,
//! a property of that name or a value handed to a call changes nothing.

use std::collections::HashMap;

use oxc_ast::ast::{
    Argument, AssignmentTargetPropertyIdentifier, BindingIdentifier, CallExpression, Expression,
    IdentifierReference, ObjectProperty, Program, SimpleAssignmentTarget, TSType, UnaryExpression,
    UnaryOperator,
};
use oxc_ast_visit::{Visit, walk};

/// Calls that may put methods on their first argument, whatever else they are
/// given.
const CHANGERS: [&str; 26] = [
    "assign",
    "assignIn",
    "assignInWith",
    "assignWith",
    "createStubInstance",
    "defineProperties",
    "defineProperty",
    "deleteProperty",
    "extend",
    "extendWith",
    "getPrototypeOf",
    "merge",
    "mergeWith",
    "mixin",
    "mock",
    "mockObject",
    "set",
    "setPrototypeOf",
    "setWith",
    "spy",
    "spyOnAll",
    "spyOnAllFunctions",
    "stubObject",
    "unset",
    "update",
    "updateWith",
];

/// Libraries whose other calls change what they are given as well.
const CHANGING_LIBRARIES: [&str; 5] = ["_", "lodash", "sinon", "sandbox", "td"];

/// Calls that replace the member their second argument names.
const SPIES: [&str; 7] = [
    "method",
    "replace",
    "replaceGetter",
    "replaceProperty",
    "replaceSetter",
    "spyOn",
    "stub",
];

#[derive(Default)]
pub(super) struct ReceiverChanges {
    /// The byte offsets of each name where the file may change it.
    pub(super) found: HashMap<String, Vec<usize>>,
    /// `(users, save)` for each write to, or spy on, one member of a name.
    /// These withhold the tests of that member and no other.
    pub(super) members: Vec<(String, String)>,
    /// Inside a call such as `test.extend({ .. })`, whose keys may be fixtures.
    in_extend: bool,
}

impl ReceiverChanges {
    pub(super) fn of(program: &Program<'_>) -> Self {
        let mut changes = Self::default();
        changes.visit_program(program);
        changes
    }

    fn change(&mut self, name: &str, start: u32) {
        self.found
            .entry(name.to_string())
            .or_default()
            .push(start as usize);
    }

    /// Notes what `Object.assign(users, ..)` or `spyOn(users, 'save')` changes.
    fn note_change(&mut self, call: &CallExpression<'_>, callee: &str) {
        let spies = SPIES.contains(&callee);
        let library = member_path(&call.callee)
            .is_some_and(|(root, _)| CHANGING_LIBRARIES.contains(&root.name.as_str()));
        if !spies && !library && !CHANGERS.contains(&callee) {
            return;
        }
        let changed = match call.arguments.first() {
            // `Object.assign(...[users, fakes])`
            Some(Argument::SpreadElement(spread)) => {
                if let Expression::ArrayExpression(list) = spread.argument.get_inner_expression() {
                    for element in list.elements.iter().filter_map(|item| item.as_expression()) {
                        if let Expression::Identifier(name) = element.get_inner_expression() {
                            self.change(&name.name, name.span.start);
                        }
                    }
                }
                return;
            }
            Some(first) => first.as_expression().map(Expression::get_inner_expression),
            None => None,
        };
        let Some((changed, keys)) = changed.and_then(member_path) else {
            return;
        };
        if reaches_the_class(&keys) {
            self.change(&changed.name, changed.span.start);
        }
        if !keys.is_empty() {
            return;
        }
        let member = call.arguments.get(1).and_then(Argument::as_expression);
        match member.map(Expression::get_inner_expression) {
            Some(Expression::StringLiteral(member)) if spies || callee == "spy" => {
                let member = member.value.to_string();
                self.members.push((changed.name.to_string(), member));
            }
            _ => self.change(&changed.name, changed.span.start),
        }
    }

    /// A write to, or a `delete` of, `target`.
    fn write(&mut self, target: &Expression<'_>) {
        if let Some((root, keys)) = member_path(target) {
            self.write_member(root, keys);
        }
    }

    /// `keys` leads from `root` to the member that is written, `None` for a key
    /// that is not written out. Only the first one names a member of `root`.
    fn write_member(&mut self, root: &IdentifierReference<'_>, keys: Vec<Option<String>>) {
        let of_the_class = reaches_the_class(&keys);
        match keys.into_iter().next() {
            Some(Some(member)) if !of_the_class => {
                self.members.push((root.name.to_string(), member));
            }
            _ => self.change(&root.name, root.span.start),
        }
    }
}

/// A change behind one of these reaches a method of every instance.
fn reaches_the_class(keys: &[Option<String>]) -> bool {
    keys.iter()
        .flatten()
        .any(|key| matches!(key.as_str(), "constructor" | "prototype" | "__proto__"))
}

/// `users` and `repo`, `save` for `(users as any).repo['save']`.
fn member_path<'e, 'a>(
    expression: &'e Expression<'a>,
) -> Option<(&'e IdentifierReference<'a>, Vec<Option<String>>)> {
    let mut keys = Vec::new();
    let mut at = expression.get_inner_expression();
    loop {
        at = match at {
            Expression::StaticMemberExpression(member) => {
                keys.push(Some(member.property.name.to_string()));
                member.object.get_inner_expression()
            }
            Expression::ComputedMemberExpression(member) => {
                keys.push(written_key(&member.expression));
                member.object.get_inner_expression()
            }
            Expression::Identifier(root) => {
                keys.reverse();
                return Some((root, keys));
            }
            _ => return None,
        };
    }
}

fn written_key(key: &Expression<'_>) -> Option<String> {
    match key.get_inner_expression() {
        Expression::StringLiteral(key) => Some(key.value.to_string()),
        Expression::NumericLiteral(key) => Some(key.value.to_string()),
        _ => None,
    }
}

/// `spyOn` for `vi.spyOn(..)`, `vi['spyOn'](..)` and `spyOn(..)`.
fn callee_name<'e>(call: &'e CallExpression<'_>) -> Option<&'e str> {
    match call.callee.get_inner_expression() {
        Expression::Identifier(name) => Some(name.name.as_str()),
        Expression::StaticMemberExpression(member) => Some(member.property.name.as_str()),
        Expression::ComputedMemberExpression(member) => match &member.expression {
            Expression::StringLiteral(key) => Some(key.value.as_str()),
            _ => None,
        },
        _ => None,
    }
}

impl<'a> Visit<'a> for ReceiverChanges {
    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        self.change(&name.name, name.span.start);
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        match target {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(name) => {
                self.change(&name.name, name.span.start);
            }
            SimpleAssignmentTarget::StaticMemberExpression(member) => {
                if let Some((root, mut keys)) = member_path(&member.object) {
                    keys.push(Some(member.property.name.to_string()));
                    self.write_member(root, keys);
                }
            }
            SimpleAssignmentTarget::ComputedMemberExpression(member) => {
                if let Some((root, mut keys)) = member_path(&member.object) {
                    keys.push(written_key(&member.expression));
                    self.write_member(root, keys);
                }
            }
            // `(users as any) = other`, `users! = other`
            _ => {
                if let Some(written) = target.get_expression() {
                    self.write(written);
                }
            }
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        property: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.change(&property.binding.name, property.binding.span.start);
        walk::walk_assignment_target_property_identifier(self, property);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator == UnaryOperator::Delete {
            self.write(&unary.argument);
        }
        walk::walk_unary_expression(self, unary);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let callee = callee_name(call);
        if let Some(callee) = callee {
            self.note_change(call, callee);
        }
        let outer = self.in_extend;
        self.in_extend |= callee == Some("extend");
        walk::walk_call_expression(self, call);
        self.in_extend = outer;
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        if self.in_extend
            && let Some(key) = property.key.static_name()
        {
            self.change(&key, property.span.start);
        }
        walk::walk_object_property(self, property);
    }

    // A name in a type is no variable.
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
}
