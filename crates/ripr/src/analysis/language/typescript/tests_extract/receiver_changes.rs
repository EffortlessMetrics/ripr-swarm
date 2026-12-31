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
//! a property of that name or a value handed to a call changes nothing, unless
//! the call names what it may replace: `wrap(users, 'save', fake)`.

use std::collections::{HashMap, HashSet};

use oxc_ast::ast::{
    Argument, AssignmentTargetPropertyIdentifier, BindingIdentifier, CallExpression, Expression,
    IdentifierReference, NewExpression, ObjectProperty, ObjectPropertyKind, Program,
    SimpleAssignmentTarget, TSType, UnaryExpression, UnaryOperator,
};
use oxc_ast_visit::{Visit, walk};

use super::super::related_tests::is_javascript_identifier_char;
use super::super::types::{Shared, TypeScriptTest};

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

/// Calls that take an object and a name and only read: `expect(users, 'save')`,
/// `Reflect.get(users, 'save')`, `assert.property(users, 'save')`.
const READERS: [&str; 10] = [
    "emit",
    "expect",
    "get",
    "getOwnPropertyDescriptor",
    "has",
    "hasOwn",
    "property",
    "respondTo",
    "toHaveBeenCalledWith",
    "toHaveBeenLastCalledWith",
];

/// A member that the file replaces on one object.
struct ReplacedMember {
    /// The variable that holds the object, `None` for `make()['save'] = fake`.
    receiver: Option<String>,
    member: String,
    /// `false` for a spy, which may still call the method.
    written: bool,
}

#[derive(Default)]
pub(super) struct ReceiverChanges {
    /// The byte offsets of each name where the file may change it.
    pub(super) found: HashMap<String, Vec<usize>>,
    /// Each write to, or spy on, one named member. These withhold the tests of
    /// that member and no other.
    members: Vec<ReplacedMember>,
    /// Inside a call such as `test.extend({ .. })`, whose keys may be fixtures.
    in_extend: bool,
}

/// What the file replaces on the receivers that keep their identity.
pub(super) struct ReplacedMembers {
    receivers: HashSet<String>,
    members: Vec<ReplacedMember>,
}

impl ReplacedMembers {
    /// Adds each member to the lists of the tests that mention its receiver. A
    /// test that builds its own object runs the real method, whatever another
    /// test does to `users`.
    pub(super) fn add_replaced_members_to(&self, tests: &mut [TypeScriptTest]) {
        if self.members.is_empty() {
            return;
        }
        // Tests that mention the same receivers share one list (#10017).
        type Lists = (Shared<String>, Shared<String>);
        let mut lists: HashMap<Vec<&str>, Lists> = HashMap::new();
        for test in tests {
            let mut mentioned: Vec<&str> = [test.reach_body_text.as_deref(), Some(&test.body_text)]
                .into_iter()
                .flatten()
                .flat_map(|text| text.split(|ch: char| !is_javascript_identifier_char(ch)))
                .filter_map(|word| self.receivers.get(word))
                .map(String::as_str)
                .collect();
            mentioned.sort_unstable();
            mentioned.dedup();
            if mentioned.is_empty() {
                continue;
            }
            let (members, functions) = lists.entry(mentioned).or_insert_with_key(|mentioned| {
                let replaced = self.members.iter().filter(|one| match &one.receiver {
                    Some(name) => mentioned.contains(&name.as_str()),
                    None => true,
                });
                let mut members = test.member_replacements_in_file.to_vec();
                let mut functions = test.function_replacements_in_file.to_vec();
                for one in replaced {
                    members.push(one.member.clone());
                    // `users['save'] = fake` also stops `users.load()` from
                    // running `save`.
                    if one.written {
                        functions.push(match &one.receiver {
                            Some(name) => format!("{name}.{}", one.member),
                            None => one.member.clone(),
                        });
                    }
                }
                for list in [&mut members, &mut functions] {
                    list.sort();
                    list.dedup();
                }
                (members.into(), functions.into())
            });
            test.member_replacements_in_file = members.clone();
            test.function_replacements_in_file = functions.clone();
        }
    }
}

impl ReceiverChanges {
    pub(super) fn of_test_program(program: &Program<'_>) -> Self {
        let mut changes = Self::default();
        changes.visit_program(program);
        changes
    }

    pub(super) fn replaced_on_receivers(self, receivers: HashSet<String>) -> ReplacedMembers {
        ReplacedMembers {
            receivers,
            members: self.members,
        }
    }

    fn note_changed_receiver(&mut self, name: &str, start: u32) {
        self.found
            .entry(name.to_string())
            .or_default()
            .push(start as usize);
    }

    fn note_replaced_member(&mut self, receiver: Option<&str>, member: String, written: bool) {
        self.members.push(ReplacedMember {
            receiver: receiver.map(str::to_string),
            member,
            written,
        });
    }

    /// Notes what `Object.assign(users, ..)` or `spyOn(users, 'save')` changes.
    fn note_receiver_call(&mut self, call: &CallExpression<'_>, callee: &str) {
        let spies = SPIES.contains(&callee);
        let library = member_path(&call.callee)
            .is_some_and(|(root, _)| CHANGING_LIBRARIES.contains(&root.name.as_str()));
        if !spies && !library && !CHANGERS.contains(&callee) {
            if !READERS.contains(&callee) {
                self.note_unlisted_receiver_call(&call.arguments);
            }
            return;
        }
        let changed = match call.arguments.first() {
            // `Object.assign(...[users, fakes])`
            Some(Argument::SpreadElement(spread)) => {
                if let Expression::ArrayExpression(list) = spread.argument.get_inner_expression() {
                    for element in list.elements.iter().filter_map(|item| item.as_expression()) {
                        if let Expression::Identifier(name) = element.get_inner_expression() {
                            self.note_changed_receiver(&name.name, name.span.start);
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
            self.note_changed_receiver(&changed.name, changed.span.start);
        }
        if !keys.is_empty() {
            return;
        }
        let member = call.arguments.get(1).and_then(Argument::as_expression);
        match member.map(Expression::get_inner_expression) {
            Some(Expression::StringLiteral(member)) if spies || callee == "spy" => {
                self.note_replaced_member(Some(&changed.name), member.value.to_string(), false);
            }
            _ => self.note_changed_receiver(&changed.name, changed.span.start),
        }
    }

    /// A function not listed here may be a spy or `Object.assign` under
    /// another one: `s(users, 'save')`, `patch(users, { save: fake })`. The
    /// members written out in the call are the ones it can replace.
    fn note_unlisted_receiver_call(&mut self, arguments: &[Argument<'_>]) {
        let mut arguments = arguments.iter().filter_map(Argument::as_expression);
        let (Some(Expression::Identifier(name)), Some(second)) = (
            arguments.next().map(Expression::get_inner_expression),
            arguments.next().map(Expression::get_inner_expression),
        ) else {
            return;
        };
        match second {
            Expression::StringLiteral(_) | Expression::TemplateLiteral(_) => {
                if let Some(member) = written_key(second) {
                    self.note_replaced_member(Some(&name.name), member, true);
                }
            }
            Expression::ObjectExpression(fakes) => {
                for property in &fakes.properties {
                    if let ObjectPropertyKind::ObjectProperty(property) = property
                        && !property.value.get_inner_expression().is_literal()
                        && let Some(key) = property.key.static_name()
                    {
                        self.note_replaced_member(Some(&name.name), key.to_string(), true);
                    }
                }
            }
            _ => {}
        }
    }

    /// A write to, or a `delete` of, `target`.
    fn note_receiver_write(&mut self, target: &Expression<'_>) {
        match (member_path(target), target.get_inner_expression()) {
            (Some((root, keys)), _) => self.note_receiver_member_write(root, keys),
            (None, Expression::StaticMemberExpression(member)) => {
                self.note_replaced_member(None, member.property.name.to_string(), true);
            }
            (None, Expression::ComputedMemberExpression(member)) => {
                self.note_unnamed_receiver_write(&member.expression);
            }
            _ => {}
        }
    }

    /// `vi.mocked(users)['save'] = fake`: the object has no name here, so it may
    /// be any of them.
    fn note_unnamed_receiver_write(&mut self, key: &Expression<'_>) {
        if let Some(member) = written_key(key) {
            self.note_replaced_member(None, member, true);
        }
    }

    /// `keys` leads from `root` to the member that is written, `None` for a key
    /// that is not written out. Only the first one names a member of `root`.
    fn note_receiver_member_write(
        &mut self,
        root: &IdentifierReference<'_>,
        keys: Vec<Option<String>>,
    ) {
        let of_the_class = reaches_the_class(&keys);
        match keys.into_iter().next() {
            Some(Some(member)) if !of_the_class => {
                self.note_replaced_member(Some(&root.name), member, true);
            }
            _ => self.note_changed_receiver(&root.name, root.span.start),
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
        Expression::TemplateLiteral(key) => key.single_quasi().map(|key| key.to_string()),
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
        self.note_changed_receiver(&name.name, name.span.start);
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        match target {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(name) => {
                self.note_changed_receiver(&name.name, name.span.start);
            }
            SimpleAssignmentTarget::StaticMemberExpression(member) => {
                if let Some((root, mut keys)) = member_path(&member.object) {
                    keys.push(Some(member.property.name.to_string()));
                    self.note_receiver_member_write(root, keys);
                }
            }
            SimpleAssignmentTarget::ComputedMemberExpression(member) => {
                if let Some((root, mut keys)) = member_path(&member.object) {
                    keys.push(written_key(&member.expression));
                    self.note_receiver_member_write(root, keys);
                } else {
                    self.note_unnamed_receiver_write(&member.expression);
                }
            }
            // `(users as any) = other`, `users! = other`
            _ => {
                if let Some(written) = target.get_expression() {
                    self.note_receiver_write(written);
                }
            }
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        property: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.note_changed_receiver(&property.binding.name, property.binding.span.start);
        walk::walk_assignment_target_property_identifier(self, property);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator == UnaryOperator::Delete {
            self.note_receiver_write(&unary.argument);
        }
        walk::walk_unary_expression(self, unary);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let callee = callee_name(call);
        match callee {
            Some(callee) => self.note_receiver_call(call, callee),
            // `stubber()(users, 'save')`
            None => self.note_unlisted_receiver_call(&call.arguments),
        }
        let outer = self.in_extend;
        self.in_extend |= callee == Some("extend");
        walk::walk_call_expression(self, call);
        self.in_extend = outer;
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        self.note_unlisted_receiver_call(&new.arguments);
        walk::walk_new_expression(self, new);
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        if self.in_extend
            && let Some(key) = property.key.static_name()
        {
            self.note_changed_receiver(&key, property.span.start);
        }
        walk::walk_object_property(self, property);
    }

    // A name in a type is no variable.
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
}
