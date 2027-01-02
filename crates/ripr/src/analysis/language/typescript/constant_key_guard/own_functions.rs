//! Another key's function that works only on what it is given (#22714).
//!
//! `{ A: 500, add(a) { return a + 1 } }`: `expect(codes.add(1)).toBe(2)`
//! passes whatever `A` is. A function that reads `this`, the constant or any
//! other name from outside itself can answer with the changed value.

use super::{is_member_chain, member};
use oxc_ast::ast::{
    AssignmentTargetPropertyIdentifier, BindingIdentifier, Declaration, Expression, Function,
    IdentifierReference, ImportExpression, SimpleAssignmentTarget, Statement, Super,
    ThisExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;
use std::collections::HashSet;

/// Built-in names whose value no module constant changes.
const BUILT_IN: &[&str] = &[
    "Array",
    "Boolean",
    "Infinity",
    "JSON",
    "Math",
    "NaN",
    "Number",
    "Object",
    "RegExp",
    "String",
    "isFinite",
    "isNaN",
    "parseFloat",
    "parseInt",
    "undefined",
];

/// Whether `value` is a function, or the name of one in `body`, that reads
/// nothing but its parameters, its own variables and built-in names.
pub(super) fn is_own_function(value: &Expression<'_>, body: &[Statement<'_>]) -> bool {
    let mut names = Names::default();
    match value {
        Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_) => {
            names.visit_expression(value);
        }
        Expression::Identifier(name) => return names_own_function(&name.name, body),
        _ => return false,
    }
    names.are_own()
}

fn names_own_function(name: &str, body: &[Statement<'_>]) -> bool {
    let mut found = 0usize;
    let mut own = false;
    let mut declares = |function: &Function<'_>| {
        if function.id.as_ref().is_some_and(|id| id.name == name) {
            let mut names = Names::default();
            names.visit_function(function, ScopeFlags::empty());
            found += 1;
            own = names.are_own();
        }
    };
    for statement in body {
        match statement {
            Statement::FunctionDeclaration(function) => declares(function),
            Statement::ExportNamedDeclaration(export) => {
                if let Some(Declaration::FunctionDeclaration(function)) = &export.declaration {
                    declares(function);
                }
            }
            _ => {}
        }
    }
    let assigned = Assigned::to(name, body);
    found == 1 && own && !assigned
}

#[derive(Default)]
struct Names {
    bound: HashSet<String>,
    read: HashSet<String>,
    receiver: bool,
}

impl Names {
    fn are_own(&self) -> bool {
        !self.receiver
            && self
                .read
                .iter()
                .all(|name| self.bound.contains(name) || BUILT_IN.contains(&name.as_str()))
    }
}

impl<'a> Visit<'a> for Names {
    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        self.bound.insert(name.name.to_string());
    }
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.read.insert(name.name.to_string());
    }
    fn visit_this_expression(&mut self, _: &ThisExpression) {
        self.receiver = true;
    }
    fn visit_super(&mut self, _: &Super) {
        self.receiver = true;
    }
    fn visit_import_expression(&mut self, _: &ImportExpression<'a>) {
        self.receiver = true;
    }
}

/// Whether the file writes a name anywhere.
struct Assigned<'n> {
    name: &'n str,
    found: bool,
}

impl<'n> Assigned<'n> {
    fn to(name: &'n str, body: &[Statement<'_>]) -> bool {
        let mut assigned = Self { name, found: false };
        for statement in body {
            assigned.visit_statement(statement);
        }
        assigned.found
    }
}

impl<'a> Visit<'a> for Assigned<'_> {
    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        self.found |= target.get_identifier_name() == Some(self.name);
        walk::walk_simple_assignment_target(self, target);
    }
    fn visit_assignment_target_property_identifier(
        &mut self,
        target: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.found |= target.binding.name == self.name;
    }
}

/// Whether `rest` is `.key(...)` with plain values as arguments, and at most
/// member reads after it (`.data().n`). A name among the arguments can hold
/// the changed value.
pub(super) fn is_call_with_plain_values(rest: &str) -> bool {
    let Some(arguments) = member(rest).and_then(|(_, after)| after.trim_start().strip_prefix('('))
    else {
        return false;
    };
    let mut quote = None;
    let mut word = String::new();
    for (at, ch) in arguments.char_indices() {
        if let Some(open) = quote {
            if ch == '\\' {
                return false;
            }
            if ch == open {
                quote = None;
            }
            continue;
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '$') {
            word.push(ch);
            continue;
        }
        let plain = word.is_empty()
            || word.starts_with(|first: char| first.is_ascii_digit())
            || matches!(word.as_str(), "true" | "false" | "null" | "undefined");
        if !plain {
            return false;
        }
        word.clear();
        match ch {
            ')' => return is_member_chain(&arguments[at + 1..]),
            '\'' | '"' => quote = Some(ch),
            ' ' | ',' | '-' | '.' | '[' | ']' => {}
            _ => return false,
        }
    }
    false
}
