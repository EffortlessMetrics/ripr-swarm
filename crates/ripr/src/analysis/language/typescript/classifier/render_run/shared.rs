//! Objects that outlive one test.
//!
//! An object or array of a module or a suite is there before the judged test
//! starts, so an earlier test, a hook or a helper may have changed it. Its
//! written value holds only when no code of the run's files writes to an
//! object that outlives a render, and no other code is given it.

use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, AssignmentExpression, AssignmentTarget, BindingPattern,
    CallExpression, Declaration, ExportDefaultDeclarationKind, Expression, ForInStatement,
    ForOfStatement, ForStatementLeft, FormalParameter, Function, IdentifierName,
    IdentifierReference, ImportDeclaration, ImportExpression, JSXElement, JSXElementName, Program,
    ReturnStatement, SimpleAssignmentTarget, Statement, TSInterfaceDeclaration, TSType,
    TaggedTemplateExpression, UnaryExpression, UpdateExpression, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::Span;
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

/// Objects of the page and the process, which hold none of these files until
/// one is put there.
const GLOBALS: &[&str] = &["document", "location", "process", "window"];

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
    "@jest/globals",
    "@tanstack/react-query",
    "@testing-library/react",
    "@testing-library/user-event",
    "class-variance-authority",
    "classnames",
    "clsx",
    "date-fns",
    "i18next",
    "lucide-react",
    "next-i18next",
    "react",
    "react-dom",
    "react-i18next",
    "react-router",
    "react-router-dom",
    "swr",
    "tailwind-merge",
    "vitest",
];

/// What one file does to objects that outlive a render.
#[derive(Clone, Default)]
pub(super) struct Sharing {
    /// It writes to an object it did not just make.
    pub(super) writes: bool,
    /// Names it hands to code that no import names.
    pub(super) given_away: Vec<String>,
    /// The imports it uses.
    pub(super) uses: Vec<Use>,
}

/// An import: loading its file runs code, and using it may hand it an object.
#[derive(Clone)]
pub(super) struct Use {
    pub(super) from: String,
    /// It is given nothing: at most the tag of elements that name no value, as
    /// in `<Check className="icon" />`.
    pub(super) given_nothing: bool,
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
        let mut imports = Imports::default();
        imports.visit_program(program);
        seen.sharing.writes |= imports.loads_more;
        seen.sharing.uses = imports.uses(program);
        seen.sharing
    }
}

/// How the names of a file are used, to tell what its imports are given.
#[derive(Default)]
struct Imports {
    /// Names used in any way but as a bare tag.
    used: Vec<String>,
    tags: Vec<String>,
    /// `cloneElement(element, { rows })` gives a tag what it does not show.
    clones: bool,
    /// `require` or `import()` names more code.
    loads_more: bool,
}

impl Imports {
    fn uses(&self, program: &Program<'_>) -> Vec<Use> {
        let has = |names: &[String], name: &str| names.iter().any(|one| one == name);
        let mut uses = Vec::new();
        for statement in &program.body {
            let (from, used, tag) = match statement {
                Statement::ImportDeclaration(import) if !import.import_kind.is_type() => {
                    let locals = || {
                        let specifiers = import.specifiers.iter().flatten();
                        specifiers.map(|one| one.local().name.as_str())
                    };
                    (
                        &import.source,
                        import.specifiers.is_none() || locals().any(|one| has(&self.used, one)),
                        locals().any(|one| has(&self.tags, one)),
                    )
                }
                Statement::ExportNamedDeclaration(export) => match &export.source {
                    Some(source) if !export.export_kind.is_type() => (source, true, false),
                    _ => continue,
                },
                Statement::ExportAllDeclaration(export) => (&export.source, true, false),
                _ => continue,
            };
            let from = from.value.as_str();
            let style = [".css", ".scss", ".sass", ".less"];
            if !from_library(from) && !style.iter().any(|end| from.ends_with(end)) {
                uses.push(Use {
                    from: from.to_string(),
                    given_nothing: !used && !(tag && self.clones),
                });
            }
        }
        uses
    }
}

impl<'a> Visit<'a> for Imports {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.loads_more |= it.name == "require";
        self.used.push(it.name.to_string());
    }

    fn visit_jsx_element(&mut self, it: &JSXElement<'a>) {
        let root = match &it.opening_element.name {
            JSXElementName::IdentifierReference(id) => Some(id.name.as_str()),
            JSXElementName::MemberExpression(member) => {
                member.get_identifier().map(|id| id.name.as_str())
            }
            _ => None,
        };
        let mut given = Given::default();
        for one in &it.opening_element.attributes {
            given.visit_jsx_attribute_item(one);
        }
        given.visit_jsx_children(&it.children);
        match root {
            Some(root) if given.names.is_empty() => self.tags.push(root.to_string()),
            _ => walk::walk_jsx_element(self, it),
        }
    }

    fn visit_identifier_name(&mut self, it: &IdentifierName<'a>) {
        self.clones |= it.name == "cloneElement";
    }

    fn visit_import_expression(&mut self, _: &ImportExpression<'a>) {
        self.loads_more = true;
    }

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}

    fn visit_ts_interface_declaration(&mut self, _: &TSInterfaceDeclaration<'a>) {}
}

/// Whether an import path names a library and no file of the project.
fn from_library(from: &str) -> bool {
    READERS.contains(&from)
        || [
            "@testing-library/",
            "next/",
            "next-i18next/",
            "node:",
            "react-dom/",
            "react-icons/",
            "react/",
        ]
        .iter()
        .any(|library| from.starts_with(library))
}

/// Whether the file exports `name`, or a value that may hold it.
pub(super) fn exports(program: &Program<'_>, name: &str) -> bool {
    program.body.iter().any(|statement| match statement {
        Statement::ExportNamedDeclaration(export) => {
            matches!(&export.declaration, Some(Declaration::VariableDeclaration(declared))
                if declared.declarations.iter().any(|one| binds(&one.id, name)))
                || export.specifiers.iter().any(|one| one.local.name() == name)
        }
        Statement::ExportDefaultDeclaration(export) => !matches!(
            &export.declaration,
            ExportDefaultDeclarationKind::FunctionDeclaration(_)
        ),
        _ => false,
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
    imported: Vec<String>,
    /// Where the accumulators in `made` are bound.
    accumulators: Vec<Span>,
}

impl Names {
    /// Whether the name always holds a value the file just made.
    fn is_made(&self, name: &str) -> bool {
        self.made.iter().any(|one| one == name)
            && ![&self.others, &self.of_module, &self.imported]
                .iter()
                .any(|names| names.iter().any(|one| one == name))
    }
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
        self.imported
            .extend(specifiers.map(|one| one.local().name.to_string()));
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        if let Some(id) = &it.id {
            self.functions.push(id.name.to_string());
        }
        walk::walk_function(self, it, flags);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Some((at, name)) = accumulator(it) {
            self.accumulators.push(at);
            self.made.push(name);
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_formal_parameter(&mut self, it: &FormalParameter<'a>) {
        if !self.accumulators.contains(&it.span) {
            bound(&it.pattern, &mut self.others);
        }
        walk::walk_formal_parameter(self, it);
    }
}

/// The `out` of `rows.reduce((out, row) => { ..; return out; }, {})`: always
/// the object the call makes, or one the callback just made.
fn accumulator(call: &CallExpression<'_>) -> Option<(Span, String)> {
    let Expression::StaticMemberExpression(member) = unwrapped(&call.callee) else {
        return None;
    };
    let [callback, start] = call.arguments.as_slice() else {
        return None;
    };
    if member.property.name != "reduce" || !is_literal(start.as_expression()?) {
        return None;
    }
    let (params, body) = match unwrapped(callback.as_expression()?) {
        Expression::ArrowFunctionExpression(arrow) => (&arrow.params, &arrow.body),
        Expression::FunctionExpression(function) => (&function.params, function.body.as_ref()?),
        _ => return None,
    };
    let first = params.items.first()?;
    let BindingPattern::BindingIdentifier(id) = &first.pattern else {
        return None;
    };
    let mut returned = Returned {
        name: id.name.as_str(),
        only_it: true,
    };
    match body.statements.as_slice() {
        [Statement::ExpressionStatement(one)] => returned.check(&one.expression),
        statements => {
            for statement in statements {
                returned.visit_statement(statement);
            }
        }
    }
    returned.only_it.then(|| (first.span, id.name.to_string()))
}

fn is_literal(value: &Expression<'_>) -> bool {
    matches!(
        unwrapped(value),
        Expression::ArrayExpression(_) | Expression::ObjectExpression(_)
    )
}

/// Whether a function returns only its value `name` or a literal.
struct Returned<'n> {
    name: &'n str,
    only_it: bool,
}

impl Returned<'_> {
    fn check(&mut self, value: &Expression<'_>) {
        let it = matches!(unwrapped(value), Expression::Identifier(id) if id.name == self.name);
        self.only_it &= it || is_literal(value);
    }
}

impl<'a> Visit<'a> for Returned<'_> {
    fn visit_return_statement(&mut self, it: &ReturnStatement<'a>) {
        if let Some(value) = &it.argument {
            self.check(value);
        }
    }
    fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}
    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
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
                // A component's `displayName` is no object of these files.
                GLOBALS.contains(&name)
                    || (self.names.functions.iter().any(|one| one == name)
                        && !self.names.others.iter().any(|other| other == name))
                    || (!self.in_test_file && self.names.is_made(name))
            }
            Expression::ArrayExpression(_) | Expression::ObjectExpression(_) => true,
            Expression::StaticMemberExpression(member) => {
                matches!(&member.object, Expression::Identifier(name)
                    if GLOBALS.contains(&name.name.as_str()))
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
        // What an import does with it is seen in its own file.
        if name.is_some_and(|name| self.names.imported.iter().any(|one| one == name)) {
            return true;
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
        // `window.rows = rows` lets any code reach it.
        if it.left.as_simple_assignment_target().is_some_and(|left| {
            !matches!(left, SimpleAssignmentTarget::AssignmentTargetIdentifier(_))
        }) {
            let mut given = Given::default();
            given.visit_expression(&it.right);
            self.sharing.given_away.extend(given.names);
        }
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
