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
//! A name an import binds may run the changed method, unless
//! [`super::quiet_imports`] has read the function it stands for. Neither is it
//! known which method runs once something replaces it on the object or on the
//! class.

use super::super::super::call_failure::builtin;
use super::super::super::module_constants::{visit_statement_exprs, visit_statements, walk_expr};
use super::super::super::module_value::names_stdlib_module;
use super::refilled::may_be_refilled;
use super::unread_field::{FieldReads, all_readers_show, is_loaded, locals_of, stored_field};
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
    /// Names some function rebinds: `global CURRENT`.
    global: BTreeSet<String>,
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
            global: BTreeSet::new(),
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
            Stmt::Global(rebound) => {
                self.global
                    .extend(rebound.names.iter().map(ToString::to_string));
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

    /// The imported names that running the method on an object of the class may
    /// use, or `None` when it may run code that no name leads to. `chain` is the
    /// class and those of its bases the file has.
    pub(super) fn of_class(&self, chain: &[&'a ast::StmtClassDef]) -> Option<BTreeSet<String>> {
        // What a field is set to counts once something reads the field.
        let mut read = FieldReads::default();
        loop {
            let walk = self.finish(self.class_walk(chain), chain, &read)?;
            if !walk.skipped.iter().any(|field| walk.reads.hold(field)) {
                return Some(walk.foreign);
            }
            read = walk.reads;
        }
    }

    fn class_walk(&self, chain: &[&'a ast::StmtClassDef]) -> Walk<'a> {
        // Of these classes only what the call runs is read, not every method.
        let names = chain.iter().map(|class| class.name.to_string());
        let mut walk = Walk {
            names: names.collect(),
            ..Walk::default()
        };
        for class in chain {
            walk.pending
                .extend(class.body.iter().filter(|part| runs_unasked(part)));
            walk.pending.extend(methods_named(class, self.method));
            let keywords = class.keywords.iter().map(|keyword| &keyword.value);
            for expr in class
                .decorator_list
                .iter()
                .chain(&class.bases)
                .chain(keywords)
            {
                walk_expr(expr, &mut |inner| {
                    if let Expr::Name(name) = inner {
                        self.name(name.id.as_str(), &mut walk);
                    }
                });
            }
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
                walk.pending.push(part);
            }
        }
        walk
    }

    /// The same for a call of the file's function `name`; `None` as well when
    /// the name is no plain function, or runs the method on any object.
    pub(super) fn of_function(&self, name: &str) -> Option<BTreeSet<String>> {
        let parts = self.parts.get(name)?;
        let functions = parts
            .iter()
            .all(|part| matches!(part, Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_)));
        if !functions {
            return None;
        }
        let mut walk = Walk::default();
        self.name(name, &mut walk);
        let walk = self.finish(walk, &[], &FieldReads::default())?;
        Some(walk.foreign)
    }

    fn finish(
        &self,
        mut walk: Walk<'a>,
        chain: &[&'a ast::StmtClassDef],
        read: &FieldReads,
    ) -> Option<Walk<'a>> {
        let shown = all_readers_show(chain, |name| self.parts.contains_key(name));
        while let Some(statement) = walk.pending.pop() {
            if walk.lost {
                return None;
            }
            let mut skipped = BTreeSet::new();
            // An object of another class may be handed on, and read elsewhere.
            let mut locals = match statement {
                Stmt::FunctionDef(function) if shown => Some(locals_of(function)),
                _ => None,
            };
            let statement = std::slice::from_ref(statement);
            visit_statements(statement, &mut |inner| {
                if matches!(inner, Stmt::ClassDef(_)) {
                    locals = None;
                }
                walk.raises |= raised_class(inner).is_some_and(|name| self.foreign.contains(name));
                walk.catches |= catches_anything(inner);
            });
            let mut skip = |inner: &Stmt| {
                let field = locals
                    .as_ref()
                    .and_then(|locals| stored_field(inner, chain, locals))
                    .filter(|field| !read.hold(field));
                skipped.extend(field.map(str::to_string));
                field.is_some()
            };
            running_exprs_but(statement, &mut skip, &mut |expr| {
                walk.reads.note(expr);
                self.expr(expr, &mut walk, chain);
            });
            walk.skipped.append(&mut skipped);
        }
        // `views = {}` in the class body, read as `self.views[name]`.
        let refilled = chain.iter().flat_map(|class| &class.body).any(|part| {
            may_be_refilled(part)
                && defined(part)
                    .iter()
                    .any(|name| walk.attributes.contains(name))
        });
        // `except Exception as error: return str(error)` returns what was raised.
        let caught = walk.raises && walk.catches;
        (!walk.lost && !self.lost && !refilled && !caught).then_some(walk)
    }

    fn expr(&self, expr: &Expr, walk: &mut Walk<'a>, chain: &[&'a ast::StmtClassDef]) {
        match expr {
            // `INT = IntParamType()` binds `INT` and reads nothing of it.
            Expr::Name(name) if is_loaded(name) => self.name(name.id.as_str(), walk),
            Expr::Attribute(attribute) => {
                let name = attribute.attr.as_str();
                walk.lost |= HIDDEN.contains(&name) || chain.is_empty() && name == self.method;
                if walk.attributes.insert(name.to_string()) {
                    walk.pending
                        .extend(chain.iter().flat_map(|class| methods_named(class, name)));
                }
            }
            _ => {}
        }
    }

    fn name(&self, name: &str, walk: &mut Walk<'a>) {
        if !walk.names.insert(name.to_string()) {
            return;
        }
        if self.foreign.contains(name) {
            walk.foreign.insert(name.to_string());
        }
        match self.parts.get(name) {
            Some(parts) => {
                walk.lost |=
                    self.global.contains(name) || parts.iter().any(|part| may_be_refilled(part));
                walk.pending.extend(parts.iter().copied());
            }
            None => walk.lost |= HIDDEN.contains(&name) && builtin(name),
        }
    }
}

/// What a walk has read and has still to read.
#[derive(Default)]
struct Walk<'a> {
    pending: Vec<&'a Stmt>,
    names: BTreeSet<String>,
    attributes: BTreeSet<String>,
    foreign: BTreeSet<String>,
    /// An imported class is raised.
    raises: bool,
    /// Some `except` takes any error.
    catches: bool,
    reads: FieldReads,
    /// Fields whose value is not looked at, because nothing read them so far.
    skipped: BTreeSet<String>,
    lost: bool,
}

/// `BadParameter` of `raise BadParameter(message)`.
fn raised_class(statement: &Stmt) -> Option<&str> {
    let Stmt::Raise(raise) = statement else {
        return None;
    };
    let class = match raise.exc.as_deref()? {
        Expr::Call(call) => call.func.as_ref(),
        class => class,
    };
    match class {
        Expr::Name(name) => Some(name.id.as_str()),
        _ => None,
    }
}

fn catches_anything(statement: &Stmt) -> bool {
    let handlers = match statement {
        Stmt::Try(tried) => &tried.handlers,
        Stmt::TryStar(tried) => &tried.handlers,
        _ => return false,
    };
    handlers.iter().any(|handler| {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        handler.type_.as_deref().is_none_or(|class| {
            let mut any = false;
            walk_expr(class, &mut |inner| {
                any |= is_named(inner, "Exception") || is_named(inner, "BaseException");
            });
            any
        })
    })
}

/// Whether `module` is a standard module that leads nowhere else.
pub(super) fn standard(module: &str) -> bool {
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
    running_exprs_but(statements, &mut |_| false, visit);
}

/// The same without the statements that `skip` names.
fn running_exprs_but(
    statements: &[Stmt],
    skip: &mut impl FnMut(&Stmt) -> bool,
    visit: &mut impl FnMut(&Expr),
) {
    visit_statements(statements, &mut |statement| match statement {
        skipped if skip(skipped) => {}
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
        // The call ends there, so the error it makes is no result. An `except`
        // that names the class reads it.
        Stmt::Raise(raise) if raised_class(statement).is_some() => {
            if let Some(Expr::Call(call)) = raise.exc.as_deref() {
                let named = call.keywords.iter().map(|keyword| &keyword.value);
                for value in call.args.iter().chain(named) {
                    walk_expr(value, visit);
                }
            }
            if let Some(cause) = &raise.cause {
                walk_expr(cause, visit);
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
