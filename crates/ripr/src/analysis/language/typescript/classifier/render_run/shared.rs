//! Objects that outlive one test.
//!
//! An object or array of a module or a suite is there before the judged test
//! starts, so an earlier test, a hook or a helper may have changed it. Its
//! written value holds only when no code of the run's files writes to an
//! object that outlives a render, and no other code is given it.

use oxc_ast::ast::{
    AssignmentExpression, AssignmentTarget, BindingPattern, CallExpression, Declaration,
    Expression, FormalParameter, ImportDeclarationSpecifier, Program, SimpleAssignmentTarget,
    Statement, UnaryExpression, UpdateExpression, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::operator::UnaryOperator;

use super::quiet::{MAKERS, from_project};
use super::value::unwrapped;

/// Methods that change their receiver.
const WRITERS: &[&str] = &[
    "add",
    "assign",
    "clear",
    "copyWithin",
    "defineProperties",
    "defineProperty",
    "delete",
    "fill",
    "pop",
    "push",
    "reverse",
    "set",
    "setPrototypeOf",
    "shift",
    "sort",
    "splice",
    "unshift",
];

/// Libraries that leave the objects they are given as they are.
const READERS: &[&str] = &[
    "react",
    "vitest",
    "@jest/globals",
    "@testing-library/react",
    "@testing-library/user-event",
];

/// What one file does to objects that outlive a render.
#[derive(Clone, Default)]
pub(super) struct Sharing {
    /// It writes to an object it did not just make.
    writes: bool,
    /// Names it hands to code of another file.
    given_away: Vec<String>,
}

impl Sharing {
    pub(super) fn read(program: &Program<'_>, in_test_file: bool) -> Self {
        let mut names = Names::default();
        names.visit_program(program);
        for statement in &program.body {
            let declared = match statement {
                Statement::VariableDeclaration(declared) => declared,
                Statement::ExportNamedDeclaration(export) => match &export.declaration {
                    Some(Declaration::VariableDeclaration(declared)) => declared,
                    _ => continue,
                },
                _ => continue,
            };
            for one in &declared.declarations {
                if let BindingPattern::BindingIdentifier(id) = &one.id {
                    names.others.push(id.name.to_string());
                }
            }
        }
        let mut seen = Writes {
            program,
            names,
            in_test_file,
            sharing: Self::default(),
        };
        seen.visit_program(program);
        seen.sharing
    }
}

/// Whether the object `name` of file `index` still is what the file says when
/// the judged test starts. File 0 is the test file, file 1 the component's,
/// which `may_be_component` finds by import path.
pub(super) fn holds(
    files: &[(&Program<'_>, &Sharing)],
    index: usize,
    name: &str,
    may_be_component: impl Fn(&str) -> bool,
) -> bool {
    let [(test, _), (component, _)] = files else {
        return false;
    };
    files.iter().all(|(_, sharing)| !sharing.writes)
        && files
            .get(index)
            .is_some_and(|(_, sharing)| !sharing.given_away.iter().any(|given| given == name))
        && (index == 0 || only_the_test_file_sees(test, component, name, may_be_component))
}

/// The test file takes only components from the component's file, and when
/// that file exports `name`, no other project file that could change it.
fn only_the_test_file_sees(
    test: &Program<'_>,
    component: &Program<'_>,
    name: &str,
    may_be_component: impl Fn(&str) -> bool,
) -> bool {
    let exported = component.body.iter().any(|statement| match statement {
        Statement::ExportNamedDeclaration(export) => {
            matches!(&export.declaration, Some(Declaration::VariableDeclaration(declared))
                if declared.declarations.iter().any(|one| binds(&one.id, name)))
                || export.specifiers.iter().any(|one| one.local.name() == name)
        }
        Statement::ExportDefaultDeclaration(export) => !matches!(
            &export.declaration,
            oxc_ast::ast::ExportDefaultDeclarationKind::FunctionDeclaration(_)
        ),
        _ => false,
    });
    let mut project_files = Vec::new();
    for statement in &test.body {
        let Statement::ImportDeclaration(import) = statement else {
            continue;
        };
        let from = import.source.value.as_str();
        if !from_project(from) || import.import_kind.is_type() {
            continue;
        }
        if !project_files.contains(&from) {
            project_files.push(from);
        }
        let takes_component = |one: &ImportDeclarationSpecifier<'_>| match one {
            ImportDeclarationSpecifier::ImportSpecifier(one) => {
                one.import_kind.is_type() || !is_plain_value(component, &one.imported.name())
            }
            ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => true,
            ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => false,
        };
        if may_be_component(from) && !import.specifiers.iter().flatten().all(takes_component) {
            return false;
        }
    }
    !exported || project_files.len() == 1
}

/// Whether `component` exports `name` as something other than a component.
fn is_plain_value(component: &Program<'_>, name: &str) -> bool {
    if !name.starts_with(|first: char| first.is_ascii_uppercase()) {
        return true;
    }
    component.body.iter().any(|statement| {
        let declared = match statement {
            Statement::VariableDeclaration(declared) => declared,
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(Declaration::VariableDeclaration(declared)) => declared,
                _ => return false,
            },
            _ => return false,
        };
        declared.declarations.iter().any(|one| {
            binds(&one.id, name)
                && !matches!(
                    one.init.as_ref().map(unwrapped),
                    Some(
                        Expression::ArrowFunctionExpression(_)
                            | Expression::FunctionExpression(_)
                            | Expression::CallExpression(_)
                    )
                )
        })
    })
}

fn binds(pattern: &BindingPattern<'_>, name: &str) -> bool {
    match pattern {
        BindingPattern::BindingIdentifier(id) => id.name == name,
        _ => true,
    }
}

/// The names a file gives to values it makes, and all its other names.
#[derive(Default)]
struct Names {
    made: Vec<String>,
    others: Vec<String>,
}

impl<'a> Visit<'a> for Names {
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        let made = match it.init.as_ref().map(unwrapped) {
            Some(
                Expression::ArrayExpression(_)
                | Expression::ObjectExpression(_)
                | Expression::NewExpression(_),
            ) => true,
            Some(Expression::CallExpression(call)) => match &call.callee {
                Expression::Identifier(name) => name.name == "useRef",
                Expression::StaticMemberExpression(member) => member.property.name == "useRef",
                _ => false,
            },
            _ => false,
        };
        if let BindingPattern::BindingIdentifier(id) = &it.id
            && made
        {
            self.made.push(id.name.to_string());
        } else {
            bound(&it.id, &mut self.others);
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_formal_parameter(&mut self, it: &FormalParameter<'a>) {
        bound(&it.pattern, &mut self.others);
        walk::walk_formal_parameter(self, it);
    }
}

pub(super) fn bound(pattern: &BindingPattern<'_>, names: &mut Vec<String>) {
    match pattern {
        BindingPattern::BindingIdentifier(id) => names.push(id.name.to_string()),
        BindingPattern::ObjectPattern(object) => {
            for property in &object.properties {
                bound(&property.value, names);
            }
            if let Some(rest) = &object.rest {
                bound(&rest.argument, names);
            }
        }
        BindingPattern::ArrayPattern(array) => {
            for element in array.elements.iter().flatten() {
                bound(element, names);
            }
            if let Some(rest) = &array.rest {
                bound(&rest.argument, names);
            }
        }
        BindingPattern::AssignmentPattern(default) => bound(&default.left, names),
    }
}

struct Writes<'p, 'a> {
    program: &'p Program<'a>,
    names: Names,
    in_test_file: bool,
    sharing: Sharing,
}

impl Writes<'_, '_> {
    /// A write to a member of `object`.
    fn write(&mut self, object: &Expression<'_>) {
        let fresh = match unwrapped(object) {
            Expression::Identifier(name) => {
                let name = name.name.as_str();
                // The page and the window hold no object of these files.
                matches!(name, "document" | "window" | "location")
                    || (!self.in_test_file
                        && self.names.made.iter().any(|made| made == name)
                        && !self.names.others.iter().any(|other| other == name))
            }
            Expression::ArrayExpression(_) | Expression::ObjectExpression(_) => true,
            Expression::StaticMemberExpression(member) => {
                matches!(&member.object, Expression::Identifier(name)
                    if matches!(name.name.as_str(), "document" | "window"))
            }
            // `rows.slice().sort()`: the copy is new.
            Expression::CallExpression(call) => {
                matches!(&call.callee, Expression::StaticMemberExpression(member)
                if matches!(
                    member.property.name.as_str(),
                    "concat" | "filter" | "flatMap" | "from" | "keys" | "map" | "slice"
                        | "split" | "toSorted" | "values" | "entries"
                ))
            }
            _ => false,
        };
        self.sharing.writes |= !fresh;
    }

    fn write_to(&mut self, target: &AssignmentTarget<'_>) {
        match target {
            AssignmentTarget::AssignmentTargetIdentifier(_) => {}
            AssignmentTarget::StaticMemberExpression(member) => self.write(&member.object),
            AssignmentTarget::ComputedMemberExpression(member) => self.write(&member.object),
            _ => self.sharing.writes = true,
        }
    }

    /// Whether the callee is code that is known to change nothing.
    fn is_known(&self, callee: &Expression<'_>) -> bool {
        let mut root = callee;
        let name = loop {
            root = match unwrapped(root) {
                Expression::Identifier(name) => break name.name.as_str(),
                Expression::CallExpression(inner) => &inner.callee,
                Expression::StaticMemberExpression(member) => &member.object,
                _ => return false,
            };
        };
        let imported_from = self.program.body.iter().find_map(|statement| {
            let Statement::ImportDeclaration(import) = statement else {
                return None;
            };
            import
                .specifiers
                .iter()
                .flatten()
                .any(|one| one.local().name == name)
                .then_some(import.source.value.as_str())
        });
        match imported_from {
            Some(from) => READERS.contains(&from),
            // A function of this file, whose writes are seen here.
            None => {
                MAKERS.contains(&name)
                    || matches!(
                        name,
                        "Object" | "console" | "expect" | "it" | "test" | "describe"
                    )
                    || self.names.others.iter().any(|other| other == name)
                    || self.declares_function(name)
            }
        }
    }

    fn declares_function(&self, name: &str) -> bool {
        self.program.body.iter().any(|statement| {
            let function = match statement {
                Statement::FunctionDeclaration(function) => Some(function),
                Statement::ExportNamedDeclaration(export) => match &export.declaration {
                    Some(Declaration::FunctionDeclaration(function)) => Some(function),
                    _ => None,
                },
                _ => None,
            };
            function
                .and_then(|function| function.id.as_ref())
                .is_some_and(|id| id.name == name)
        })
    }
}

impl<'a> Visit<'a> for Writes<'_, '_> {
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        self.write_to(&it.left);
        walk::walk_assignment_expression(self, it);
    }

    fn visit_update_expression(&mut self, it: &UpdateExpression<'a>) {
        match &it.argument {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(_) => {}
            SimpleAssignmentTarget::StaticMemberExpression(member) => self.write(&member.object),
            SimpleAssignmentTarget::ComputedMemberExpression(member) => self.write(&member.object),
            _ => self.sharing.writes = true,
        }
        walk::walk_update_expression(self, it);
    }

    fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
        if it.operator == UnaryOperator::Delete {
            match unwrapped(&it.argument) {
                Expression::StaticMemberExpression(member) => self.write(&member.object),
                Expression::ComputedMemberExpression(member) => self.write(&member.object),
                _ => self.sharing.writes = true,
            }
        }
        walk::walk_unary_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        match unwrapped(&it.callee) {
            Expression::StaticMemberExpression(member)
                if WRITERS.contains(&member.property.name.as_str()) =>
            {
                match &member.object {
                    // `Object.assign(rows, ..)` writes to its first argument.
                    Expression::Identifier(name)
                        if matches!(name.name.as_str(), "Object" | "Reflect") =>
                    {
                        match it.arguments.first().and_then(|first| first.as_expression()) {
                            Some(target) => self.write(target),
                            None => self.sharing.writes = true,
                        }
                    }
                    object => self.write(object),
                }
            }
            // `rows[name](..)` may be any method.
            Expression::ComputedMemberExpression(_) => self.sharing.writes = true,
            callee if !self.is_known(callee) => {
                let mut given = Given::default();
                given.visit_arguments(&it.arguments);
                self.sharing.given_away.extend(given.names);
            }
            _ => {}
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &oxc_ast::ast::NewExpression<'a>) {
        if !self.is_known(&it.callee) {
            let mut given = Given::default();
            given.visit_arguments(&it.arguments);
            self.sharing.given_away.extend(given.names);
        }
        walk::walk_new_expression(self, it);
    }
}

/// Every name in the arguments of a call.
#[derive(Default)]
struct Given {
    names: Vec<String>,
}

impl<'a> Visit<'a> for Given {
    fn visit_identifier_reference(&mut self, it: &oxc_ast::ast::IdentifierReference<'a>) {
        self.names.push(it.name.to_string());
    }
}
