//! What the names of a test file are bound to, so that `test`, `context` or
//! `q` is read as a runner only where the file does not make it something
//! else (#23031).

use super::{GLOBAL_OBJECTS, ROOTS, chain};
use crate::analysis::language::typescript::tests_extract::TEST_RUNNER_MODULES;
use oxc_ast::ast::{
    AssignmentTarget, BindingPattern, Expression, IdentifierReference, ImportDeclarationSpecifier,
    ObjectPropertyKind, VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Built by the file from its own values, none of them a runner.
    Own,
    /// A parameter, catch or loop binding, or a `let` declared without a
    /// value.
    Param,
    /// An import from a module that is no runner.
    Imported,
    /// What a call that takes no runner returned.
    Made,
    /// A value, function or class that holds a runner, loads one or reads
    /// the global object.
    Holds,
    /// Anything else, which may be a runner.
    Open,
}

/// How often a file is read again for names that are used above their
/// declaration, before the reading gives up and trusts none.
const PASSES: usize = 6;

/// The bindings of one test file.
#[derive(Default)]
pub(super) struct FileNames {
    bound: HashMap<String, Vec<(Span, Kind)>>,
    /// Names bound to a runner's test or suite functions.
    runners: HashSet<String>,
    /// Names written after they are declared.
    assigned: HashSet<String>,
    passed_around: bool,
}

impl FileNames {
    pub(super) fn of_program(program: &oxc_ast::ast::Program<'_>) -> Self {
        // A helper may call one declared below it, so each pass reads the
        // bindings of the pass before.
        let mut earlier = Self::default();
        for _ in 0..PASSES {
            let mut scan = Scan {
                earlier: std::mem::take(&mut earlier),
                ..Scan::default()
            };
            scan.visit_program(program);
            if scan.names.bound == scan.earlier.bound
                && scan.names.assigned == scan.earlier.assigned
            {
                return scan.names;
            }
            earlier = scan.names;
        }
        earlier.passed_around = true;
        earlier
    }

    /// The innermost binding of `name` around offset `at`.
    fn kind(&self, name: &str, at: u32) -> Option<Kind> {
        self.bound
            .get(name)?
            .iter()
            .filter(|(scope, _)| scope.start <= at && at < scope.end)
            // A value the file builds wins over an import of the same name.
            .min_by_key(|(scope, kind)| (scope.end - scope.start, *kind != Kind::Own))
            .map(|(_, kind)| *kind)
    }

    /// Whether `name` at `at` is a value the file builds, so calling through
    /// it registers nothing. Passing a runner around lets any of them hold it.
    pub(super) fn is_own(&self, name: &str, at: u32) -> bool {
        !self.passed_around
            && !self.assigned.contains(name)
            && self.kind(name, at) == Some(Kind::Own)
    }

    /// Whether reading a member of `name` at `at` reads no runner. A parameter
    /// counts too: `rows.map((it) => it.only)`. Calling `.only("..", fn)` on
    /// one still reads as a focus.
    fn reads_own(&self, name: &str, at: u32) -> bool {
        self.is_own(name, at)
            || (!self.passed_around
                && !self.assigned.contains(name)
                && self.kind(name, at) == Some(Kind::Param))
    }

    /// Whether `name` at `at` is a runner's test or suite function.
    pub(super) fn is_runner(&self, name: &str, at: u32) -> bool {
        // The name test first: most references are to neither.
        if !(ROOTS.contains(&name) || self.runners.contains(name))
            || self.reads_own(name, at)
            || self.kind(name, at) == Some(Kind::Made)
        {
            return false;
        }
        // `context` and `suite` are common names for other things.
        if matches!(name, "context" | "suite") && self.kind(name, at) == Some(Kind::Imported) {
            return false;
        }
        true
    }

    pub(super) fn is_imported(&self, name: &str, at: u32) -> bool {
        matches!(self.kind(name, at), Some(Kind::Imported | Kind::Made))
    }

    pub(super) fn runner_is_passed_around(&self) -> bool {
        self.passed_around
    }
}

fn is_scalar(value: &Expression<'_>) -> bool {
    matches!(
        value,
        Expression::StringLiteral(_)
            | Expression::TemplateLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::ArrowFunctionExpression(_)
            | Expression::FunctionExpression(_)
    )
}

/// `make()`, `new Make()`, `make().part`, awaited or not.
fn is_call_result(value: &Expression<'_>) -> bool {
    match value.get_inner_expression() {
        Expression::CallExpression(_) | Expression::NewExpression(_) => true,
        Expression::AwaitExpression(awaited) => is_call_result(&awaited.argument),
        Expression::StaticMemberExpression(member) => is_call_result(&member.object),
        _ => false,
    }
}

/// The names the callback of `import("vitest").then(..)` binds.
fn runner_module_parameters(call: &oxc_ast::ast::CallExpression<'_>) -> Vec<String> {
    let Expression::StaticMemberExpression(then) = &call.callee else {
        return Vec::new();
    };
    let Expression::ImportExpression(import) = then.object.get_inner_expression() else {
        return Vec::new();
    };
    let runner_module = matches!(&import.source, Expression::StringLiteral(source)
        if TEST_RUNNER_MODULES.contains(&source.value.as_str()));
    let parameters = match call.arguments.first().and_then(|a| a.as_expression()) {
        Some(Expression::ArrowFunctionExpression(arrow)) => &arrow.params,
        Some(Expression::FunctionExpression(function)) => &function.params,
        _ => return Vec::new(),
    };
    if then.property.name != "then" || !runner_module {
        return Vec::new();
    }
    parameters.items.first().map_or_else(Vec::new, |first| {
        first
            .pattern
            .get_binding_identifiers()
            .into_iter()
            .map(|id| id.name.to_string())
            .collect()
    })
}

/// Whether `value` is a written name of a runner module.
fn names_runner_module(value: &Expression<'_>) -> Option<bool> {
    let source = match value.get_inner_expression() {
        Expression::StringLiteral(source) => source.value.as_str(),
        Expression::TemplateLiteral(source) if source.expressions.is_empty() => {
            source.quasis.first()?.value.cooked.as_ref()?.as_str()
        }
        _ => return None,
    };
    Some(TEST_RUNNER_MODULES.contains(&source))
}

/// The specifier of `require("..")` or `await import("..")`.
fn loaded<'e>(init: &'e Expression<'_>) -> Option<&'e str> {
    let source = match init.get_inner_expression() {
        Expression::CallExpression(call) if matches!(&call.callee, Expression::Identifier(id) if id.name == "require") => {
            call.arguments.first()?.as_expression()?
        }
        Expression::AwaitExpression(awaited) => match &awaited.argument {
            Expression::ImportExpression(import) => &import.source,
            _ => return None,
        },
        _ => return None,
    };
    match source {
        Expression::StringLiteral(source) => Some(source.value.as_str()),
        _ => None,
    }
}

/// The name an assignment writes, or whose member it writes.
fn written_root(target: &AssignmentTarget<'_>) -> Option<String> {
    let mut object = match target {
        AssignmentTarget::AssignmentTargetIdentifier(id) => return Some(id.name.to_string()),
        AssignmentTarget::StaticMemberExpression(member) => &member.object,
        AssignmentTarget::ComputedMemberExpression(member) => &member.object,
        _ => return None,
    };
    loop {
        match object.get_inner_expression() {
            Expression::Identifier(root) => return Some(root.name.to_string()),
            Expression::StaticMemberExpression(member) => object = &member.object,
            Expression::ComputedMemberExpression(member) => object = &member.object,
            _ => return None,
        }
    }
}

struct Written<'n>(&'n mut HashSet<String>);

impl<'a> Visit<'a> for Written<'_> {
    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        self.0.insert(identifier.name.to_string());
    }

    // `h.t = x` writes a member, not `h`.
    fn visit_member_expression(&mut self, _: &oxc_ast::ast::MemberExpression<'a>) {}
}

#[derive(Default)]
struct Scan {
    names: FileNames,
    /// What the pass before bound.
    earlier: FileNames,
    /// The `require` and `import()` calls that are a declarator's whole value.
    whole_loads: HashSet<u32>,
    /// Enclosing block scopes, innermost last, and which of them are functions.
    scopes: Vec<(Span, bool)>,
    /// Offsets of references that only call, read a member of, or alias.
    heads: HashSet<u32>,
    /// References to runners, to what holds one, to the global object and
    /// loads of a runner module seen so far.
    runner_references: usize,
    /// References to imports and to values of unknown origin, which may be or
    /// hand out a runner: `() => myTest`.
    foreign_references: usize,
}

impl Scan {
    fn bind(&mut self, name: &str, kind: Kind, hoisted: bool) {
        let scope = self
            .scopes
            .iter()
            .rev()
            .find(|(_, function)| !hoisted || *function)
            .map(|(span, _)| *span);
        if let Some(scope) = scope {
            self.names
                .bound
                .entry(name.to_string())
                .or_default()
                .push((scope, kind));
        }
    }

    fn scoped(&mut self, span: Span, function: bool, walk: impl FnOnce(&mut Self)) {
        self.scopes.push((span, function));
        walk(self);
        self.scopes.pop();
    }

    fn head(&mut self, expression: &Expression<'_>) {
        if let Some((_, at, _)) = chain(expression) {
            self.heads.insert(at);
        }
    }

    /// Whether `value` is made of nothing from elsewhere.
    fn built_here(&self, value: &Expression<'_>) -> bool {
        match value.get_inner_expression() {
            Expression::ObjectExpression(object) => {
                object.properties.iter().all(|property| match property {
                    ObjectPropertyKind::ObjectProperty(property) => {
                        self.built_here(&property.value)
                    }
                    ObjectPropertyKind::SpreadProperty(spread) => self.built_here(&spread.argument),
                })
            }
            Expression::ArrayExpression(array) => array.elements.iter().all(|element| {
                element
                    .as_expression()
                    .is_some_and(|element| self.built_here(element))
            }),
            Expression::NewExpression(new) => self.built_here(&new.callee),
            Expression::ClassExpression(_) => true,
            value if is_scalar(value) => true,
            // `context.make()`, `q.items`, `other`: as its root is.
            value => chain(value).is_some_and(|(root, at, _)| {
                !GLOBAL_OBJECTS.contains(&root) && self.names.is_own(root, at)
            }),
        }
    }

    /// Runner and foreign references seen so far.
    fn outside_references(&self) -> usize {
        self.runner_references + self.foreign_references
    }

    /// What a function or class binds, given the references before it.
    fn enclosed(&self, outside: usize, runners: usize) -> Kind {
        if self.runner_references > runners {
            Kind::Holds
        } else if self.outside_references() > outside {
            Kind::Open
        } else {
            Kind::Own
        }
    }

    /// A `require` or `import()`. One of a runner module hands the runner on;
    /// one with a specifier built at run time may.
    fn load(&mut self, at: u32, runner_module: Option<bool>) {
        match runner_module {
            Some(true) => {
                self.runner_references += 1;
                self.names.passed_around |= !self.whole_loads.contains(&at);
            }
            Some(false) => {}
            None => self.foreign_references += 1,
        }
    }

    /// What a declarator binds, given how many runner or foreign references
    /// its value holds.
    fn declared(&self, init: &Expression<'_>, outside: usize, runners: usize) -> Kind {
        if let Some(source) = loaded(init) {
            return if TEST_RUNNER_MODULES.contains(&source) {
                Kind::Open
            } else {
                Kind::Imported
            };
        }
        if outside == 0 && self.built_here(init) {
            Kind::Own
        } else if runners > 0 {
            Kind::Holds
        } else if is_call_result(init) {
            Kind::Made
        } else {
            Kind::Open
        }
    }
}

impl<'a> Visit<'a> for Scan {
    fn visit_program(&mut self, program: &oxc_ast::ast::Program<'a>) {
        // The whole file, whatever leads or trails the first statement.
        self.scoped(Span::new(0, u32::MAX), true, |scan| {
            walk::walk_program(scan, program);
        });
    }

    fn visit_function(
        &mut self,
        function: &oxc_ast::ast::Function<'a>,
        flags: oxc_syntax::scope::ScopeFlags,
    ) {
        let declared = function.is_declaration();
        let (outside, runners) = (self.outside_references(), self.runner_references);
        self.scoped(function.span, true, |scan| {
            walk::walk_function(scan, function, flags);
        });
        if declared && let Some(id) = &function.id {
            let kind = self.enclosed(outside, runners);
            self.bind(id.name.as_str(), kind, false);
        }
    }

    fn visit_arrow_function_expression(
        &mut self,
        arrow: &oxc_ast::ast::ArrowFunctionExpression<'a>,
    ) {
        self.scoped(arrow.span, true, |scan| {
            walk::walk_arrow_function_expression(scan, arrow);
        });
    }

    fn visit_block_statement(&mut self, block: &oxc_ast::ast::BlockStatement<'a>) {
        self.scoped(block.span, false, |scan| {
            walk::walk_block_statement(scan, block);
        });
    }

    fn visit_class(&mut self, class: &oxc_ast::ast::Class<'a>) {
        let (outside, runners) = (self.outside_references(), self.runner_references);
        walk::walk_class(self, class);
        if let Some(id) = &class.id {
            let kind = self.enclosed(outside, runners);
            self.bind(id.name.as_str(), kind, false);
        }
    }

    fn visit_formal_parameter(&mut self, parameter: &oxc_ast::ast::FormalParameter<'a>) {
        for id in parameter.pattern.get_binding_identifiers() {
            self.bind(id.name.as_str(), Kind::Param, true);
        }
        walk::walk_formal_parameter(self, parameter);
    }

    fn visit_catch_clause(&mut self, clause: &oxc_ast::ast::CatchClause<'a>) {
        self.scoped(clause.span, false, |scan| {
            if let Some(parameter) = &clause.param {
                for id in parameter.pattern.get_binding_identifiers() {
                    scan.bind(id.name.as_str(), Kind::Param, false);
                }
            }
            walk::walk_catch_clause(scan, clause);
        });
    }

    fn visit_for_of_statement(&mut self, statement: &oxc_ast::ast::ForOfStatement<'a>) {
        self.scoped(statement.span, false, |scan| {
            walk::walk_for_of_statement(scan, statement);
        });
    }

    fn visit_variable_declaration(&mut self, declaration: &oxc_ast::ast::VariableDeclaration<'a>) {
        let hoisted = declaration.kind == VariableDeclarationKind::Var;
        for declarator in &declaration.declarations {
            let Some(init) = &declarator.init else {
                // A loop binding, or a `let` written later.
                for id in declarator.id.get_binding_identifiers() {
                    self.bind(id.name.as_str(), Kind::Param, hoisted);
                }
                walk::walk_variable_declarator(self, declarator);
                continue;
            };
            // `const t = test.skip` is an alias, followed by name.
            if matches!(declarator.id, BindingPattern::BindingIdentifier(_)) {
                self.head(init);
            }
            let from_runner =
                chain(init).is_some_and(|(root, at, _)| self.names.is_runner(root, at));
            let runner_module =
                loaded(init).is_some_and(|source| TEST_RUNNER_MODULES.contains(&source));
            if loaded(init).is_some() {
                let load = match init.get_inner_expression() {
                    Expression::AwaitExpression(awaited) => &awaited.argument,
                    other => other,
                };
                self.whole_loads.insert(load.span().start);
            }
            let before = self.outside_references();
            let runners = self.runner_references;
            walk::walk_variable_declarator(self, declarator);
            let kind = self.declared(
                init,
                self.outside_references() - before,
                self.runner_references - runners,
            );
            for id in declarator.id.get_binding_identifiers() {
                self.bind(id.name.as_str(), kind, hoisted);
            }
            match &declarator.id {
                BindingPattern::BindingIdentifier(id) => {
                    if from_runner {
                        self.names.runners.insert(id.name.to_string());
                    }
                }
                BindingPattern::ObjectPattern(pattern) => {
                    for property in &pattern.properties {
                        let runner = property
                            .key
                            .static_name()
                            .is_some_and(|key| ROOTS.contains(&key.as_ref()));
                        for id in property.value.get_binding_identifiers() {
                            if runner && (from_runner || runner_module) {
                                self.names.runners.insert(id.name.to_string());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn visit_import_declaration(&mut self, import: &oxc_ast::ast::ImportDeclaration<'a>) {
        let runner_module = TEST_RUNNER_MODULES.contains(&import.source.value.as_str());
        for specifier in import.specifiers.iter().flatten() {
            let local = specifier.local().name.as_str();
            let kind = if runner_module {
                Kind::Open
            } else {
                Kind::Imported
            };
            self.bind(local, kind, false);
            let runner = runner_module
                && match specifier {
                    ImportDeclarationSpecifier::ImportSpecifier(named) => {
                        ROOTS.contains(&named.imported.name().as_str())
                    }
                    ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => true,
                    ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => false,
                };
            if runner {
                self.names.runners.insert(local.to_string());
            }
        }
    }

    fn visit_assignment_expression(&mut self, assignment: &oxc_ast::ast::AssignmentExpression<'a>) {
        if let AssignmentTarget::AssignmentTargetIdentifier(target) = &assignment.left {
            self.head(&assignment.right);
            let name = target.name.to_string();
            if chain(&assignment.right).is_some_and(|(root, at, _)| self.names.is_runner(root, at))
            {
                self.names.runners.insert(name.clone());
                self.names.assigned.insert(name);
            } else if !self.built_here(&assignment.right) && !is_call_result(&assignment.right) {
                // A value of unknown origin may be a runner.
                self.names.assigned.insert(name);
            }
        } else {
            // `({ t } = fixtures)` writes each name it lists.
            let mut written = Written(&mut self.names.assigned);
            written.visit_assignment_target(&assignment.left);
        }
        let before = self.outside_references();
        walk::walk_assignment_expression(self, assignment);
        // `h.d = myTest` and `get = () => myTest` put an outside value in a
        // name the file built.
        if self.outside_references() > before
            && !is_call_result(&assignment.right)
            && let Some(name) = written_root(&assignment.left)
        {
            self.names.assigned.insert(name);
        }
    }

    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        self.head(&call.callee);
        // `import("vitest").then((m) => ..)` hands the runner to a parameter.
        for id in runner_module_parameters(call) {
            self.names.runners.insert(id.clone());
            self.names.assigned.insert(id);
        }
        // `require("vitest")`, `jest.requireActual(..)`, but not `vi.mock(..)`.
        let mocks = matches!(&call.callee, Expression::StaticMemberExpression(member)
            if matches!(member.property.name.as_str(), "mock" | "doMock" | "unmock" | "doUnmock"));
        if let Some(first) = call.arguments.first().and_then(|a| a.as_expression()) {
            let runner_module = names_runner_module(first);
            let require =
                matches!(&call.callee, Expression::Identifier(id) if id.name == "require");
            if !mocks && (require || runner_module == Some(true)) {
                self.load(call.span.start, runner_module);
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_import_expression(&mut self, import: &oxc_ast::ast::ImportExpression<'a>) {
        self.load(import.span.start, names_runner_module(&import.source));
        walk::walk_import_expression(self, import);
    }

    // `[globalThis.test]` hands a runner on without naming it.
    fn visit_member_expression(&mut self, expression: &oxc_ast::ast::MemberExpression<'a>) {
        if let Expression::Identifier(object) = expression.object().get_inner_expression()
            && GLOBAL_OBJECTS.contains(&object.name.as_str())
            && expression
                .static_property_name()
                .is_some_and(|name| ROOTS.contains(&name))
            && !self.heads.contains(&object.span.start)
        {
            self.names.passed_around = true;
        }
        walk::walk_member_expression(self, expression);
    }

    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        let at = identifier.span().start;
        let name = identifier.name.as_str();
        let kind = self
            .earlier
            .kind(name, at)
            .or_else(|| self.names.kind(name, at));
        // A name written after its declaration holds whatever was put there.
        let written = self.names.assigned.contains(name) || self.earlier.assigned.contains(name);
        self.foreign_references +=
            usize::from(written || matches!(kind, Some(Kind::Imported | Kind::Made | Kind::Open)));
        let global_object = kind.is_none() && GLOBAL_OBJECTS.contains(&name);
        self.runner_references += usize::from(global_object || kind == Some(Kind::Holds));
        if self.names.is_runner(name, at) {
            self.runner_references += 1;
            self.names.passed_around |= !self.heads.contains(&at);
        }
    }

    fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}

    fn visit_ts_type_annotation(&mut self, _: &oxc_ast::ast::TSTypeAnnotation<'a>) {}
}
