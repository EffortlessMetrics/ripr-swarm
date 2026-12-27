//! uvu test files: which registrations their `run()` calls execute.
//!
//! uvu collects `test("title", fn)` and `Dates("title", fn)` for
//! `const Dates = suite("Date")` until the collector's own `run()` takes the
//! list (#11137). A registration made after the last `run()`, or in a suite
//! that is never run, does not execute, and one `only` keeps the others from
//! running. So the reading takes a flat file or nothing: imports, constants
//! that run no code, functions that never name a collector, plain
//! registrations and `run()` calls, with every registration followed by a run
//! of its collector.

use super::*;
use oxc_ast::ast::{Argument, CallExpression, ImportDeclarationSpecifier, VariableDeclarationKind};
use oxc_ast_visit::{Visit, walk};
use std::collections::HashSet;

/// A collector and whether it holds registrations no `run()` has taken yet.
struct Collector {
    name: String,
    suite: bool,
    pending: bool,
}

/// The names of the suites of a uvu file whose registrations all run, or
/// `None` for any other file.
pub(super) fn run_suites(statements: &[Statement<'_>]) -> Option<Vec<String>> {
    // The factory and the collectors, by local name.
    let mut factories: Vec<String> = Vec::new();
    let mut collectors: Vec<Collector> = Vec::new();
    let mut functions: Vec<NamesUsed> = Vec::new();
    for statement in statements {
        match statement {
            Statement::ImportDeclaration(import) => {
                if import.source.value != "uvu" || import.import_kind == ImportOrExportKind::Type {
                    continue;
                }
                for specifier in import.specifiers.iter().flatten() {
                    // `import * as uvu` could register through a member.
                    let ImportDeclarationSpecifier::ImportSpecifier(named) = specifier else {
                        return None;
                    };
                    let local = named.local.name.to_string();
                    match super::owners::module_export_name_text(&named.imported).as_deref() {
                        _ if named.import_kind == ImportOrExportKind::Type => {}
                        // Only the unrenamed form has a registration reading.
                        Some("test") if local == "test" => collectors.push(Collector {
                            name: local,
                            suite: false,
                            pending: false,
                        }),
                        Some("suite") => factories.push(local),
                        // Other named imports (`exec`, …) are unrelated to admission.
                        _ => {}
                    }
                }
            }
            Statement::EmptyStatement(_) => {}
            Statement::FunctionDeclaration(function) => {
                let mut names = NamesUsed::default();
                names.visit_function(function, oxc_syntax::scope::ScopeFlags::Function);
                functions.push(names);
            }
            Statement::VariableDeclaration(declaration) => {
                if declaration.kind != VariableDeclarationKind::Const {
                    return None;
                }
                for declarator in &declaration.declarations {
                    let BindingPattern::BindingIdentifier(name) = &declarator.id else {
                        return None;
                    };
                    let bound = name.name.as_str();
                    if factories.iter().any(|factory| factory == bound)
                        || collectors.iter().any(|collector| collector.name == bound)
                    {
                        return None;
                    }
                    let init = declarator.init.as_ref()?;
                    if is_suite(init, &factories) {
                        collectors.push(Collector {
                            name: name.name.to_string(),
                            suite: true,
                            pending: false,
                        });
                    } else {
                        let mut names = NamesUsed::default();
                        if !runs_no_code(init) {
                            return None;
                        }
                        names.visit_expression(init);
                        functions.push(names);
                    }
                }
            }
            Statement::ExpressionStatement(expression) => {
                let Expression::CallExpression(call) = &expression.expression else {
                    return None;
                };
                read_call(call, &mut collectors)?;
            }
            _ => return None,
        }
    }
    let known = |name: &str| {
        factories.iter().any(|factory| factory == name)
            || collectors.iter().any(|collector| collector.name == name)
    };
    let complete = !collectors.is_empty()
        && collectors.iter().all(|collector| !collector.pending)
        && !functions
            .iter()
            .any(|names| names.0.iter().any(|name| known(name)));
    complete.then(|| {
        collectors
            .into_iter()
            .filter(|collector| collector.suite)
            .map(|collector| collector.name)
            .collect()
    })
}

/// `suite("title")` through the imported factory.
fn is_suite(init: &Expression<'_>, factories: &[String]) -> bool {
    matches!(init, Expression::CallExpression(call)
        if !call.optional
            && matches!(&call.callee, Expression::Identifier(callee)
                if factories.iter().any(|factory| callee.name == factory.as_str()))
            && matches!(call.arguments.as_slice(), [] | [Argument::StringLiteral(_)]))
}

/// A registration or a `run()` of one collector.
fn read_call(call: &CallExpression<'_>, collectors: &mut [Collector]) -> Option<()> {
    if call.optional {
        return None;
    }
    match &call.callee {
        Expression::Identifier(callee) => {
            let collector = named(collectors, callee.name.as_str())?;
            let [Argument::StringLiteral(_), callback] = call.arguments.as_slice() else {
                return None;
            };
            // uvu awaits the handler result, but never iterates it.
            if !matches!(
                callback,
                Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_)
            ) || oracle::callback_is_generator(callback)
            {
                return None;
            }
            // A callback that names a collector could register or run.
            collector.pending = true;
            let mut names = NamesUsed::default();
            names.visit_argument(callback);
            (!collectors
                .iter()
                .any(|collector| names.0.contains(&collector.name)))
            .then_some(())
        }
        Expression::StaticMemberExpression(member)
            if !member.optional && member.property.name == "run" && call.arguments.is_empty() =>
        {
            let Expression::Identifier(object) = &member.object else {
                return None;
            };
            named(collectors, object.name.as_str())?.pending = false;
            Some(())
        }
        _ => None,
    }
}

fn named<'c>(collectors: &'c mut [Collector], name: &str) -> Option<&'c mut Collector> {
    collectors
        .iter_mut()
        .find(|collector| collector.name == name)
}

/// Whether evaluating a constant's initializer calls nothing.
fn runs_no_code(init: &Expression<'_>) -> bool {
    match init {
        Expression::StaticMemberExpression(member) => {
            matches!(&member.object, Expression::Identifier(_))
        }
        Expression::ArrowFunctionExpression(_)
        | Expression::FunctionExpression(_)
        | Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        _ => false,
    }
}

/// Every name a function refers to outside its own bindings.
#[derive(Default)]
struct NamesUsed(Vec<String>);

#[derive(Default)]
struct ScopedNames {
    scopes: Vec<HashSet<String>>,
    names: Vec<String>,
}

impl ScopedNames {
    fn push(&mut self) {
        self.scopes.push(HashSet::new());
    }

    fn pop(&mut self) {
        self.scopes.pop();
    }

    fn bind(&mut self, name: &str) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string());
        }
    }

    fn reference(&mut self, name: &str) {
        if !self.scopes.iter().any(|scope| scope.contains(name)) {
            self.names.push(name.to_string());
        }
    }

    fn into_outer(self) -> NamesUsed {
        NamesUsed(self.names)
    }
}

fn bind_binding_pattern(scopes: &mut ScopedNames, pattern: &BindingPattern<'_>) {
    match pattern {
        BindingPattern::BindingIdentifier(ident) => scopes.bind(ident.name.as_str()),
        BindingPattern::ArrayPattern(array) => {
            for binding in (&array.elements).into_iter().flatten() {
                bind_binding_pattern(scopes, binding);
            }
        }
        BindingPattern::ObjectPattern(object) => {
            for property in &object.properties {
                bind_binding_pattern(scopes, &property.value);
            }
            if let Some(rest) = &object.rest
                && let BindingPattern::BindingIdentifier(ident) = &rest.argument
            {
                scopes.bind(ident.name.as_str());
            }
        }
        BindingPattern::AssignmentPattern(assignment) => {
            bind_binding_pattern(scopes, &assignment.left);
        }
    }
}

fn bind_formal_parameters(scopes: &mut ScopedNames, params: &oxc_ast::ast::FormalParameters<'_>) {
    if let Some(rest) = &params.rest {
        bind_binding_pattern(scopes, &rest.rest.argument);
    }
    for param in &params.items {
        bind_binding_pattern(scopes, &param.pattern);
    }
}

impl<'a> Visit<'a> for ScopedNames {
    fn visit_binding_identifier(&mut self, ident: &oxc_ast::ast::BindingIdentifier<'a>) {
        self.bind(ident.name.as_str());
    }

    fn visit_identifier_reference(&mut self, name: &oxc_ast::ast::IdentifierReference<'a>) {
        self.reference(name.name.as_str());
    }

    fn visit_block_statement(&mut self, block: &oxc_ast::ast::BlockStatement<'a>) {
        self.push();
        walk::walk_block_statement(self, block);
        self.pop();
    }

    fn visit_function(
        &mut self,
        function: &oxc_ast::ast::Function<'_>,
        flags: oxc_syntax::scope::ScopeFlags,
    ) {
        self.push();
        bind_formal_parameters(self, &function.params);
        walk::walk_function(self, function, flags);
        self.pop();
    }

    fn visit_arrow_function_expression(
        &mut self,
        arrow: &oxc_ast::ast::ArrowFunctionExpression<'a>,
    ) {
        self.push();
        bind_formal_parameters(self, &arrow.params);
        walk::walk_arrow_function_expression(self, arrow);
        self.pop();
    }
}

impl NamesUsed {
    fn visit_argument(&mut self, callback: &Argument<'_>) {
        let mut scopes = ScopedNames::default();
        match callback {
            Argument::ArrowFunctionExpression(arrow) => {
                scopes.visit_arrow_function_expression(arrow);
            }
            Argument::FunctionExpression(function) => {
                scopes.visit_function(function, oxc_syntax::scope::ScopeFlags::Function);
            }
            _ => return,
        }
        *self = scopes.into_outer();
    }
}

impl<'a> Visit<'a> for NamesUsed {
    fn visit_identifier_reference(&mut self, name: &oxc_ast::ast::IdentifierReference<'a>) {
        self.0.push(name.name.to_string());
    }
}

#[cfg(test)]
mod tests;
