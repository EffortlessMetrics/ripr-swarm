//! Objects that outlive one test.
//!
//! An object or array of a module or a suite is there before the judged test
//! starts, so an earlier test, a hook or a helper may have changed it. Its
//! written value holds only when no code of the run's files writes to an
//! object that outlives a render, and no other code is given it.

use oxc_ast::ast::{
    Argument, AssignmentExpression, AssignmentTarget, BindingPattern, CallExpression, Declaration,
    Expression, ForInStatement, ForOfStatement, ForStatementLeft, FormalParameter, Function,
    IdentifierName, IdentifierReference, ImportDeclaration, ImportDeclarationSpecifier,
    ImportExpression, JSXElement, JSXElementName, Program, SimpleAssignmentTarget, Statement,
    TSInterfaceDeclaration, TSType, TaggedTemplateExpression, UnaryExpression, UpdateExpression,
    VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::{operator::UnaryOperator, scope::ScopeFlags};

use super::quiet::MAKERS;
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

/// Array and text methods that only read their receiver and arguments.
const LOOKUPS: &[&str] = &[
    "at",
    "concat",
    "endsWith",
    "every",
    "filter",
    "find",
    "findIndex",
    "flat",
    "flatMap",
    "forEach",
    "includes",
    "indexOf",
    "join",
    "map",
    "padEnd",
    "padStart",
    "reduce",
    "repeat",
    "replace",
    "slice",
    "some",
    "split",
    "startsWith",
    "toFixed",
    "toLocaleString",
    "toLowerCase",
    "toSorted",
    "toString",
    "toUpperCase",
    "trim",
];

/// Libraries that leave the objects they are given as they are.
const READERS: &[&str] = &[
    "class-variance-authority",
    "classnames",
    "clsx",
    "react",
    "react-dom",
    "tailwind-merge",
    "vitest",
    "@jest/globals",
    "@testing-library/react",
    "@testing-library/user-event",
];

/// What one file does to objects that outlive a render.
#[derive(Clone, Default)]
pub(super) struct Sharing {
    /// It writes to an object it did not just make, or code that is not read
    /// may do so.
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
                    names.of_module.push(id.name.to_string());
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
        if !in_test_file {
            let mut unread = Unread::of(program);
            unread.visit_program(program);
            seen.sharing.writes |= unread.may_write;
        }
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
        && only_the_test_file_sees(test, component, may_be_component)
}

/// The test file takes only components from the component's file, and imports
/// no other file of the project.
fn only_the_test_file_sees(
    test: &Program<'_>,
    component: &Program<'_>,
    may_be_component: impl Fn(&str) -> bool,
) -> bool {
    let mut project_files = Vec::new();
    for statement in &test.body {
        let Statement::ImportDeclaration(import) = statement else {
            continue;
        };
        let from = import.source.value.as_str();
        if from_library(from) || import.import_kind.is_type() {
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
    project_files.len() == 1
}

/// Whether an import path names a library and no file of the project. Another
/// path without a dot may be an alias of a project file.
pub(super) fn from_library(from: &str) -> bool {
    READERS.contains(&from)
        || ["@testing-library/", "node:", "react-dom/", "react/"]
            .iter()
            .any(|library| from.starts_with(library))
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

/// The names a file gives to values it makes and to functions it writes, those
/// of the module itself, and all its other names.
#[derive(Default)]
struct Names {
    made: Vec<String>,
    functions: Vec<String>,
    of_module: Vec<String>,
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
        } else if let BindingPattern::BindingIdentifier(id) = &it.id
            && matches!(
                it.init.as_ref().map(unwrapped),
                Some(Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_))
            )
        {
            self.functions.push(id.name.to_string());
        } else {
            bound(&it.id, &mut self.others);
        }
        walk::walk_variable_declarator(self, it);
    }

    /// `let rows = []; rows = ROWS;`: the name holds another object now.
    fn visit_simple_assignment_target(&mut self, it: &SimpleAssignmentTarget<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = it {
            self.others.push(id.name.to_string());
        }
        walk::walk_simple_assignment_target(self, it);
    }

    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        let specifiers = it.specifiers.iter().flatten();
        self.others
            .extend(specifiers.map(|one| one.local().name.to_string()));
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        if let Some(id) = &it.id {
            self.functions.push(id.name.to_string());
        }
        walk::walk_function(self, it, flags);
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
                        && !self.names.others.iter().any(|other| other == name)
                        && !self.names.of_module.iter().any(|other| other == name))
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

    /// Whether the callee is code that is known to change nothing it is given,
    /// or a function of this file, whose writes are seen here.
    fn is_known(&self, callee: &Expression<'_>) -> bool {
        let callee = unwrapped(callee);
        let mut root = callee;
        let mut members = Vec::new();
        let name = loop {
            root = match unwrapped(root) {
                Expression::Identifier(name) => break Some(name.name.as_str()),
                Expression::CallExpression(inner) => &inner.callee,
                Expression::StaticMemberExpression(member) => {
                    members.push(member.property.name.as_str());
                    &member.object
                }
                _ => break None,
            };
        };
        // `Object.assign.call(null, rows, ..)` runs what stands before it.
        if members
            .iter()
            .any(|member| matches!(*member, "call" | "apply" | "bind"))
        {
            return false;
        }
        let from = name.and_then(|name| self.imported_from(name));
        if let Some(from) = from {
            return READERS.contains(&from);
        }
        if members.first().is_some_and(|last| LOOKUPS.contains(last)) {
            return true;
        }
        let Some(name) = name else {
            return false;
        };
        let bound = [&self.names.others, &self.names.made];
        if bound
            .iter()
            .any(|names| names.iter().any(|one| one == name))
        {
            return false;
        }
        match members.as_slice() {
            [] if self.names.functions.iter().any(|one| one == name) => true,
            _ if matches!(name, "expect" | "it" | "test" | "describe") => true,
            [] => MAKERS.contains(&name),
            ["entries" | "freeze" | "fromEntries" | "is" | "keys" | "values"]
                if name == "Object" =>
            {
                true
            }
            [_] => name == "console" || MAKERS.contains(&name),
            _ => false,
        }
    }

    fn imported_from(&self, name: &str) -> Option<&str> {
        self.program.body.iter().find_map(|statement| {
            let Statement::ImportDeclaration(import) = statement else {
                return None;
            };
            import
                .specifiers
                .iter()
                .flatten()
                .any(|one| one.local().name == name)
                .then_some(import.source.value.as_str())
        })
    }

    fn give(&mut self, arguments: &[Argument<'_>]) {
        let mut given = Given::default();
        for argument in arguments {
            given.visit_argument(argument);
        }
        self.sharing.given_away.extend(given.names);
    }

    /// `for (rows[0] of others)` writes in its head.
    fn write_in_head(&mut self, head: &ForStatementLeft<'_>) {
        if let Some(target) = head.as_assignment_target() {
            self.write_to(target);
        }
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
                self.give(&it.arguments);
            }
            _ => {}
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        self.write_in_head(&it.left);
        walk::walk_for_of_statement(self, it);
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        self.write_in_head(&it.left);
        walk::walk_for_in_statement(self, it);
    }

    fn visit_tagged_template_expression(&mut self, it: &TaggedTemplateExpression<'a>) {
        if !self.is_known(&it.tag) {
            let mut given = Given::default();
            given.visit_template_literal(&it.quasi);
            self.sharing.given_away.extend(given.names);
        }
        walk::walk_tagged_template_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &oxc_ast::ast::NewExpression<'a>) {
        if !self.is_known(&it.callee) {
            self.give(&it.arguments);
        }
        walk::walk_new_expression(self, it);
    }
}

/// What the component's file does with imports whose code is not read. Such
/// an import may stand as the tag of an element that is given no value, as
/// `<Check className="icon" />` does. Used in any other way, it may be handed
/// an object under some name, or return a function that changes one.
struct Unread {
    imports: Vec<String>,
    may_write: bool,
}

impl Unread {
    fn of(program: &Program<'_>) -> Self {
        let mut imports = vec!["require".to_string()];
        for statement in &program.body {
            if let Statement::ImportDeclaration(import) = statement
                && !import.import_kind.is_type()
                && !from_library(import.source.value.as_str())
            {
                let locals = import.specifiers.iter().flatten();
                imports.extend(locals.map(|one| one.local().name.to_string()));
            }
        }
        Self {
            imports,
            may_write: false,
        }
    }
}

impl<'a> Visit<'a> for Unread {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.may_write |= self.imports.iter().any(|one| it.name == one.as_str());
    }

    fn visit_jsx_element(&mut self, it: &JSXElement<'a>) {
        let root = match &it.opening_element.name {
            JSXElementName::IdentifierReference(id) => Some(id.name.as_str()),
            JSXElementName::MemberExpression(member) => {
                member.get_identifier().map(|id| id.name.as_str())
            }
            _ => None,
        };
        let unread = root.is_some_and(|root| self.imports.iter().any(|one| one == root));
        if unread {
            let mut given = Given::default();
            for one in &it.opening_element.attributes {
                given.visit_jsx_attribute_item(one);
            }
            given.visit_jsx_children(&it.children);
            self.may_write |= !given.names.is_empty();
        } else {
            walk::walk_jsx_element(self, it);
        }
    }

    /// `cloneElement(element, { rows })` gives a tag what it does not show.
    fn visit_identifier_name(&mut self, it: &IdentifierName<'a>) {
        self.may_write |= it.name == "cloneElement";
    }

    fn visit_import_expression(&mut self, _: &ImportExpression<'a>) {
        self.may_write = true;
    }

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}

    fn visit_ts_interface_declaration(&mut self, _: &TSInterfaceDeclaration<'a>) {}
}

/// Every name in the arguments of a call.
#[derive(Default)]
struct Given {
    names: Vec<String>,
}

impl<'a> Visit<'a> for Given {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.names.push(it.name.to_string());
    }
}
