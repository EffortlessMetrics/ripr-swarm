//! Where the values an inserted body changes go: into the function's result,
//! into an attribute a test can read, or nowhere (#21929).
//!
//! The walk runs the body, then the statements after it, block by block
//! outwards. It holds the names, attributes and constant-key items whose value
//! the body changed, adds what is computed from them, and drops what is bound
//! again. A changed value shows when a `return`, a `raise`, a condition or a
//! loop reads it. `print(n)` and `log.info(n)` hand it to nothing the function
//! returns; `out.append(n)` changes `out`.
//!
//! What is not read keeps the value from showing.

use crate::analysis::language::python::module_constants::{
    visit_exprs_in_statements, visit_statement_exprs, walk_expr,
};
use rustpython_parser::ast::{self, Expr, ExprContext, Ranged, Stmt};
use std::collections::BTreeSet;

/// What an inserted body changes that a test can read.
#[derive(Default)]
pub(super) struct Shown {
    /// The result.
    pub(super) result: bool,
    /// Attributes left changed on an object the caller may hold
    /// (`self.total = 0`), which only a test that reads one of them sees.
    pub(super) attributes: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Name(String),
    /// `self.total`, as written.
    Attribute(String),
    /// `d["n"]`: the name and the constant key, with one quote style.
    Item(String, String),
}

#[derive(Clone)]
struct Flow<'a> {
    source: &'a str,
    /// The function's own names: a method called on one of them changes it.
    own: &'a [String],
    changed: BTreeSet<Place>,
    /// Attributes changed on a path that has left the function.
    left: BTreeSet<Place>,
    result: bool,
    ended: bool,
}

/// Runs `body`, then `after`, the blocks a call goes on with, innermost first.
pub(super) fn shown(source: &str, own: &[String], body: &[Stmt], after: &[&[Stmt]]) -> Shown {
    let mut flow = Flow {
        source,
        own,
        changed: BTreeSet::new(),
        left: BTreeSet::new(),
        result: false,
        ended: false,
    };
    flow.body(body);
    for block in after {
        flow.rest(block);
    }
    let attributes = flow
        .left
        .iter()
        .chain(&flow.changed)
        .filter_map(|place| match place {
            Place::Attribute(text) => text.rsplit('.').next().map(str::to_string),
            _ => None,
        })
        .collect();
    Shown {
        result: flow.result,
        attributes,
    }
}

/// The plain name on whose value, or on a part of whose value, an expression
/// statement calls a method (`items` in `items.append(v)`).
fn changed_by_method(call: &ast::ExprCall) -> Option<&str> {
    let Expr::Attribute(method) = call.func.as_ref() else {
        return None;
    };
    let mut holder = method.value.as_ref();
    loop {
        holder = match holder {
            Expr::Subscript(item) => item.value.as_ref(),
            Expr::Attribute(part) => part.value.as_ref(),
            Expr::Name(name) if !matches!(name.id.as_str(), "self" | "cls") => {
                return Some(name.id.as_str());
            }
            _ => return None,
        };
    }
}

/// The names, attributes and constant-key items some expressions read.
#[derive(Default)]
struct Reads {
    names: Vec<String>,
    attributes: Vec<String>,
    items: Vec<(String, String)>,
}

impl Reads {
    fn add(&mut self, expr: &Expr, source: &str) {
        match expr {
            Expr::Name(name) if matches!(name.ctx, ExprContext::Load) => {
                self.names.push(name.id.to_string());
            }
            Expr::Attribute(read) if matches!(read.ctx, ExprContext::Load) => {
                self.attributes.push(text(expr, source).to_string());
            }
            Expr::Subscript(item) => {
                if let Some(Place::Item(name, key)) = item_place(item, source) {
                    self.items.push((name, key));
                }
            }
            _ => {}
        }
    }

    fn holds(&self, place: &Place) -> bool {
        match place {
            Place::Name(name) => self.names.contains(name),
            Place::Attribute(text) => self.attributes.contains(text),
            // Every mention of `d` other than `d["another key"]`.
            Place::Item(name, key) => {
                let others = self
                    .items
                    .iter()
                    .filter(|(held, other)| held == name && other != key)
                    .count();
                self.names.iter().filter(|read| *read == name).count() > others
            }
        }
    }
}

fn text<'a>(expr: &Expr, source: &'a str) -> &'a str {
    source
        .get(usize::from(expr.range().start())..usize::from(expr.range().end()))
        .unwrap_or_default()
}

fn item_place(item: &ast::ExprSubscript, source: &str) -> Option<Place> {
    match (item.value.as_ref(), item.slice.as_ref()) {
        (Expr::Name(name), key @ Expr::Constant(_)) => Some(Place::Item(
            name.id.to_string(),
            text(key, source).replace('"', "'"),
        )),
        _ => None,
    }
}

impl Flow<'_> {
    fn place(&self, target: &Expr) -> Option<Place> {
        match target {
            Expr::Name(name) => Some(Place::Name(name.id.to_string())),
            Expr::Attribute(_) => Some(Place::Attribute(text(target, self.source).to_string())),
            Expr::Subscript(item) => {
                item_place(item, self.source).or_else(|| match item.value.as_ref() {
                    // `d[n] = 0` changes `d`, and binds no known item again.
                    Expr::Name(name) => Some(Place::Name(name.id.to_string())),
                    _ => None,
                })
            }
            _ => None,
        }
    }

    fn reads(&self, visit: impl FnOnce(&mut dyn FnMut(&Expr))) -> bool {
        let mut reads = Reads::default();
        visit(&mut |expr| reads.add(expr, self.source));
        self.changed.iter().any(|place| reads.holds(place))
    }

    fn reads_expr(&self, expr: &Expr) -> bool {
        self.reads(|mut visit| walk_expr(expr, &mut visit))
    }

    /// Whether `stmt` or anything in it reads a changed value.
    fn reads_all(&self, stmts: &[Stmt]) -> bool {
        self.reads(|mut visit| visit_exprs_in_statements(stmts, &mut visit))
    }

    /// `target` is bound; `changed` when the value differs with the body run.
    fn bind(&mut self, target: &Expr, changed: bool) {
        match target {
            Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
                for target in elts {
                    self.bind(target, changed);
                }
            }
            Expr::Starred(starred) => self.bind(&starred.value, changed),
            _ => {
                let Some(place) = self.place(target) else {
                    return;
                };
                if changed {
                    self.changed.insert(place);
                    return;
                }
                if let Expr::Subscript(item) = target
                    && matches!(place, Place::Name(_))
                {
                    if self.reads_expr(&item.slice) {
                        self.changed.insert(place);
                    }
                    return;
                }
                if let Place::Name(name) = &place {
                    let within = format!("{name}.");
                    self.changed.retain(|held| match held {
                        Place::Item(holder, _) => holder != name,
                        Place::Attribute(text) => !text.starts_with(&within),
                        Place::Name(_) => true,
                    });
                }
                self.changed.remove(&place);
            }
        }
    }

    fn leave(&mut self) {
        self.ended = true;
        self.left.extend(
            self.changed
                .iter()
                .filter(|place| matches!(place, Place::Attribute(_)))
                .cloned(),
        );
    }

    /// The inserted body: everything it binds is changed, and leaving shows.
    fn body(&mut self, body: &[Stmt]) {
        for stmt in body {
            if self.result {
                return;
            }
            match stmt {
                Stmt::Return(_) | Stmt::Raise(_) | Stmt::Assert(_) => self.result = true,
                Stmt::Assign(assign) => {
                    for target in &assign.targets {
                        self.bind(target, true);
                    }
                }
                Stmt::AugAssign(assign) => self.bind(&assign.target, true),
                Stmt::AnnAssign(assign) if assign.value.is_some() => {
                    self.bind(&assign.target, true);
                }
                Stmt::Delete(delete) => {
                    for target in &delete.targets {
                        self.bind(target, true);
                    }
                }
                Stmt::With(with) => self.body(&with.body),
                Stmt::Try(tried) => self.body(&tried.body),
                // Whichever way the inner condition goes.
                Stmt::If(inner) => {
                    let (mut taken, mut skipped) = (self.clone(), self.clone());
                    taken.body(&inner.body);
                    skipped.body(&inner.orelse);
                    match (taken.result, skipped.result) {
                        (true, true) => self.result = true,
                        (true, false) => self.changed = skipped.changed,
                        (false, true) => self.changed = taken.changed,
                        (false, false) => {
                            self.changed = taken
                                .changed
                                .intersection(&skipped.changed)
                                .cloned()
                                .collect();
                        }
                    }
                }
                Stmt::Expr(expr) => match expr.value.as_ref() {
                    Expr::Yield(_) | Expr::YieldFrom(_) => self.result = true,
                    Expr::Call(call) => self.method(call, true),
                    _ => {}
                },
                _ => {}
            }
        }
    }

    /// `items.append(v)` on one of the function's own names.
    fn method(&mut self, call: &ast::ExprCall, changed: bool) {
        if let Some(name) = changed_by_method(call)
            && self.own.iter().any(|own| own == name)
            && (changed
                || call.args.iter().any(|value| self.reads_expr(value))
                || call
                    .keywords
                    .iter()
                    .any(|word| self.reads_expr(&word.value)))
        {
            self.changed.insert(Place::Name(name.to_string()));
        }
    }

    /// The code after the arm: the old code, which only passes changes on.
    fn rest(&mut self, body: &[Stmt]) {
        for stmt in body {
            if self.result || self.ended {
                return;
            }
            match stmt {
                Stmt::Return(_) | Stmt::Raise(_) => {
                    self.result = self.reads_all(std::slice::from_ref(stmt));
                    self.leave();
                }
                Stmt::Assign(assign) => {
                    let changed = self.reads_expr(&assign.value);
                    for target in &assign.targets {
                        self.bind(target, changed);
                    }
                }
                Stmt::AnnAssign(assign) => {
                    if let Some(value) = &assign.value {
                        let changed = self.reads_expr(value);
                        self.bind(&assign.target, changed);
                    }
                }
                // The target keeps what it held.
                Stmt::AugAssign(assign) => {
                    if self.reads_expr(&assign.value) {
                        self.bind(&assign.target, true);
                    }
                }
                Stmt::Delete(delete) => {
                    for target in &delete.targets {
                        self.bind(target, false);
                    }
                }
                Stmt::Expr(expr) => match expr.value.as_ref() {
                    Expr::Call(call) => self.method(call, false),
                    Expr::Yield(_) | Expr::YieldFrom(_) => {
                        self.result = self.reads_expr(&expr.value);
                    }
                    _ => {}
                },
                Stmt::If(inner) => {
                    if self.reads_expr(&inner.test) {
                        self.result = true;
                        return;
                    }
                    let (mut taken, mut skipped) = (self.clone(), self.clone());
                    taken.rest(&inner.body);
                    skipped.rest(&inner.orelse);
                    self.result = taken.result || skipped.result;
                    self.ended = taken.ended && skipped.ended;
                    self.changed.clear();
                    for path in [taken, skipped] {
                        self.left.extend(path.left);
                        if !path.ended {
                            self.changed.extend(path.changed);
                        }
                    }
                }
                Stmt::With(with) => {
                    self.result = self.reads(|mut visit| visit_statement_exprs(stmt, &mut visit));
                    for item in &with.items {
                        if let Some(target) = &item.optional_vars {
                            self.bind(target, false);
                        }
                    }
                    self.rest(&with.body);
                }
                Stmt::Try(tried) => {
                    self.result = self.reads_all(&tried.orelse)
                        || self.reads_all(&tried.finalbody)
                        || tried.handlers.iter().any(|handler| {
                            let ast::ExceptHandler::ExceptHandler(handler) = handler;
                            self.reads_all(&handler.body)
                        });
                    self.rest(&tried.body);
                    self.ended &= tried.handlers.is_empty();
                }
                // The body may not run, so it binds nothing for good.
                Stmt::For(repeated) => {
                    self.result = self.reads_expr(&repeated.iter);
                    self.repeat(Some(&repeated.target), &repeated.body);
                    self.rest(&repeated.orelse);
                }
                Stmt::While(repeated) => {
                    self.repeat(None, &repeated.body);
                    self.result |= self.reads_expr(&repeated.test);
                    self.rest(&repeated.orelse);
                }
                _ => self.result = self.reads_all(std::slice::from_ref(stmt)),
            }
        }
    }

    fn repeat(&mut self, target: Option<&Expr>, body: &[Stmt]) {
        // Twice: a value one round computes is read by the next.
        for _ in 0..2 {
            let mut round = self.clone();
            if let Some(target) = target {
                round.bind(target, false);
            }
            round.rest(body);
            self.result |= round.result;
            self.left.extend(round.left);
            self.changed.extend(round.changed);
        }
    }
}
