//! Whether another class's method may leave its file (#23094).
//!
//! ```python
//! import src.other
//!
//! class FileError(UsageError):
//!     def format_message(self):
//!         return src.other.legacy()     # runs `NoOption(..).format_message()`
//! ```
//!
//! Only the owner's file is read here, so what another file of the project does
//! is unknown: it may run the changed method. Neither is it known which method
//! runs once something replaces it on the object or on the class.

use super::super::super::call_failure::builtin;
use super::super::super::module_constants::{visit_statement_exprs, visit_statements, walk_expr};
use super::super::super::module_value::names_stdlib_module;
use super::{defined, methods_named};
use rustpython_parser::ast::{self, Expr, ExprContext, Stmt};
use std::collections::{BTreeMap, BTreeSet};

/// Standard modules that find code by name or hand out live objects.
const FINDERS: [&str; 6] = [
    "gc",
    "importlib",
    "inspect",
    "pkgutil",
    "runpy",
    "zipimport",
];

/// Names and attributes that lead to code the text does not spell.
const HIDDEN: [&str; 9] = [
    "__import__",
    "__subclasses__",
    "_getframe",
    "eval",
    "exec",
    "getattr",
    "globals",
    "modules",
    "setattr",
];

pub(super) struct WayOut<'a> {
    method: &'a str,
    /// The top-level statements that bind each name.
    parts: BTreeMap<String, Vec<&'a Stmt>>,
    /// Top-level statements that are no definition and no import.
    plain: Vec<&'a Stmt>,
    /// Names an import from outside the standard library binds.
    foreign: BTreeSet<String>,
    /// Nothing can be said: such a module is imported with `*`, or the method
    /// is written to as an attribute.
    lost: bool,
}

impl<'a> WayOut<'a> {
    pub(super) fn read(body: &'a [Stmt], method: &'a str) -> Self {
        let mut found = Self {
            method,
            parts: BTreeMap::new(),
            plain: Vec::new(),
            foreign: BTreeSet::new(),
            lost: false,
        };
        for part in body {
            for name in defined(part) {
                found.parts.entry(name).or_default().push(part);
            }
            if !matches!(
                part,
                Stmt::ClassDef(_)
                    | Stmt::FunctionDef(_)
                    | Stmt::AsyncFunctionDef(_)
                    | Stmt::Import(_)
                    | Stmt::ImportFrom(_)
            ) {
                found.plain.push(part);
            }
        }
        visit_statements(body, &mut |statement| found.import(statement));
        let mut written = false;
        running_exprs(body, &mut |expr| match expr {
            Expr::Attribute(attribute) if !matches!(attribute.ctx, ExprContext::Load) => {
                written |= attribute.attr.as_str() == method;
            }
            // `setattr(FileError, "format_message", ..)`.
            Expr::Call(call) => {
                written |= is_named(&call.func, "setattr")
                    && call.args.get(1).and_then(text) == Some(method);
            }
            _ => {}
        });
        found.lost |= written;
        found
    }

    fn import(&mut self, statement: &Stmt) {
        match statement {
            Stmt::Import(import) => {
                for alias in &import.names {
                    if !standard(alias.name.as_str()) {
                        let bound = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
                        let bound = bound.split('.').next().unwrap_or(bound);
                        self.foreign.insert(bound.to_string());
                    }
                }
            }
            Stmt::ImportFrom(import) => {
                let level = import.level.as_ref().map_or(0, |level| level.to_u32());
                let module = import.module.as_ref().map_or("", |module| module.as_str());
                if level == 0 && standard(module) {
                    return;
                }
                for alias in &import.names {
                    self.lost |= alias.name.as_str() == "*";
                    let bound = alias.asname.as_ref().unwrap_or(&alias.name);
                    self.foreign.insert(bound.to_string());
                }
            }
            _ => {}
        }
    }

    /// Whether running the method on an object of the class may run code of
    /// another file. `chain` is the class and those of its bases the file has.
    pub(super) fn from(&self, chain: &[&'a ast::StmtClassDef]) -> bool {
        if self.lost {
            return true;
        }
        let mut pending: Vec<&'a Stmt> = Vec::new();
        let mut attributes: BTreeSet<String> = BTreeSet::new();
        let mut names: BTreeSet<String> = BTreeSet::new();
        for class in chain {
            pending.extend(class.body.iter().filter(|part| runs_unasked(part)));
            pending.extend(methods_named(class, self.method));
            let keywords = class.keywords.iter().map(|keyword| &keyword.value);
            for expr in class
                .decorator_list
                .iter()
                .chain(&class.bases)
                .chain(keywords)
            {
                walk_expr(expr, &mut |inner| {
                    if let Expr::Name(name) = inner {
                        names.insert(name.id.to_string());
                    }
                });
            }
        }
        let mut out = names.iter().any(|name| self.leads_out(name));
        for name in &names {
            pending.extend(self.parts.get(name).into_iter().flatten().copied());
        }
        // `patch(FileError)` at the top of the file.
        for part in &self.plain {
            let mut touches = false;
            running_exprs(std::slice::from_ref(*part), &mut |expr| {
                touches |= chain
                    .iter()
                    .any(|class| is_named(expr, class.name.as_str()));
            });
            if touches {
                pending.push(part);
            }
        }
        while let Some(statement) = pending.pop() {
            if out {
                return true;
            }
            running_exprs(std::slice::from_ref(statement), &mut |expr| match expr {
                Expr::Name(name) => {
                    let name = name.id.as_str();
                    out |= self.leads_out(name);
                    if names.insert(name.to_string()) {
                        pending.extend(self.parts.get(name).into_iter().flatten().copied());
                    }
                }
                Expr::Attribute(attribute) => {
                    let name = attribute.attr.as_str();
                    out |= HIDDEN.contains(&name);
                    if attributes.insert(name.to_string()) {
                        pending.extend(chain.iter().flat_map(|class| methods_named(class, name)));
                    }
                }
                _ => {}
            });
        }
        out
    }

    fn leads_out(&self, name: &str) -> bool {
        self.foreign.contains(name)
            || self
                .parts
                .get(name)
                .is_some_and(|parts| parts.iter().any(|part| waits_for_a_value(part)))
            || (HIDDEN.contains(&name) && builtin(name) && !self.parts.contains_key(name))
    }
}

fn standard(module: &str) -> bool {
    names_stdlib_module(module) && !FINDERS.contains(&module.split('.').next().unwrap_or_default())
}

/// Python runs these without a call that spells their name: a statement of the
/// class body, and `__init__`, `__str__` and the like.
fn runs_unasked(part: &Stmt) -> bool {
    let name = match part {
        Stmt::FunctionDef(function) => function.name.as_str(),
        Stmt::AsyncFunctionDef(function) => function.name.as_str(),
        _ => return true,
    };
    name.starts_with("__") && name.ends_with("__")
}

/// `HOOK = None`: another file may put a function there.
fn waits_for_a_value(statement: &Stmt) -> bool {
    let value = match statement {
        Stmt::Assign(assign) => &assign.value,
        Stmt::AnnAssign(assign) => match &assign.value {
            Some(value) => value,
            None => return false,
        },
        _ => return false,
    };
    matches!(value.as_ref(), Expr::Constant(constant) if constant.value.is_none())
}

fn is_named(expr: &Expr, wanted: &str) -> bool {
    matches!(expr, Expr::Name(name) if name.id.as_str() == wanted)
}

fn text(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Constant(constant) => constant.value.as_str().map(String::as_str),
        _ => None,
    }
}

/// Every expression that running the statements may read: annotations are left
/// out, and the class an `except` names is read.
fn running_exprs(statements: &[Stmt], visit: &mut impl FnMut(&Expr)) {
    visit_statements(statements, &mut |statement| match statement {
        Stmt::FunctionDef(function) => {
            heads(&function.decorator_list, &function.args, visit);
        }
        Stmt::AsyncFunctionDef(function) => {
            heads(&function.decorator_list, &function.args, visit);
        }
        Stmt::AnnAssign(assign) => {
            walk_expr(&assign.target, visit);
            if let Some(value) = &assign.value {
                walk_expr(value, visit);
            }
        }
        Stmt::Try(ast::StmtTry { handlers, .. })
        | Stmt::TryStar(ast::StmtTryStar { handlers, .. }) => {
            for ast::ExceptHandler::ExceptHandler(handler) in handlers {
                if let Some(class) = &handler.type_ {
                    walk_expr(class, visit);
                }
            }
        }
        other => visit_statement_exprs(other, visit),
    });
}

fn heads(decorators: &[Expr], arguments: &ast::Arguments, visit: &mut impl FnMut(&Expr)) {
    for decorator in decorators {
        walk_expr(decorator, visit);
    }
    for argument in arguments
        .posonlyargs
        .iter()
        .chain(&arguments.args)
        .chain(&arguments.kwonlyargs)
    {
        if let Some(default) = &argument.default {
            walk_expr(default, visit);
        }
    }
}
