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
use crate::analysis::language::python::sink_alignment::pattern_binds_name;
use rustpython_parser::ast::{self, Expr, ExprContext, Ranged, Stmt};
use std::cell::Cell;
use std::collections::BTreeSet;

/// What an inserted body changes that a test can read.
#[derive(Default)]
pub(super) struct Shown {
    /// The result.
    pub(super) result: bool,
    /// Attributes left changed on an object the caller may hold
    /// (`self.total = 0`), which only a test that reads one of them sees.
    pub(super) attributes: BTreeSet<String>,
    /// An assertion the body adds, or one that reads a changed value. It shows
    /// when it does not hold.
    pub(super) asserts: bool,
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
    own: &'a BTreeSet<String>,
    /// An assertion the body adds, or one that reads a changed value.
    asserts: &'a Cell<bool>,
    changed: BTreeSet<Place>,
    /// Changed on a path that has left the function. Only an attribute of it
    /// can still show, or what a `finally` reads.
    left: BTreeSet<Place>,
    /// Changed before some statement that may fail, so where a handler starts.
    caught: BTreeSet<Place>,
    result: bool,
    ended: bool,
}

/// Methods that write a log record and change nothing the function returns.
const LOGGING: [&str; 9] = [
    "critical",
    "debug",
    "error",
    "exception",
    "fatal",
    "info",
    "log",
    "warn",
    "warning",
];

/// Code that follows the arm, innermost first.
pub(super) enum After<'a> {
    /// The rest of a block.
    Block(&'a [Stmt]),
    /// The `finally` of the `try` whose `else` the arm stands in.
    Finally(&'a [Stmt]),
    /// The rest of the `try` body the arm stands in, and that `try`.
    Try(Vec<After<'a>>, &'a ast::StmtTry),
}

/// `size = 0`, `size: int = -1`, `sizes = []`: nothing in it can fail.
fn binds_a_constant(stmt: &Stmt) -> bool {
    let value = match stmt {
        Stmt::Assign(assign) => Some(&assign.value),
        Stmt::AnnAssign(assign) => assign.value.as_ref(),
        _ => None,
    };
    value.is_some_and(|value| match value.as_ref() {
        Expr::Constant(_) => true,
        Expr::UnaryOp(unary) => matches!(unary.operand.as_ref(), Expr::Constant(_)),
        Expr::List(list) => list.elts.is_empty(),
        Expr::Dict(dict) => dict.keys.is_empty(),
        _ => false,
    })
}

/// Runs `body`, then `after`.
pub(super) fn shown(
    source: &str,
    own: &BTreeSet<String>,
    body: &[Stmt],
    after: &[After<'_>],
) -> Shown {
    let asserts = Cell::new(false);
    let mut flow = Flow {
        source,
        own,
        asserts: &asserts,
        changed: BTreeSet::new(),
        left: BTreeSet::new(),
        caught: BTreeSet::new(),
        result: false,
        ended: false,
    };
    flow.body(body);
    flow.go_on(after);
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
        asserts: asserts.get(),
    }
}

/// The names, attributes and constant-key items some expressions read, with
/// where each is read.
#[derive(Default)]
struct Reads {
    names: Vec<(String, usize)>,
    /// The attribute as written, and the plain name it is an attribute of.
    attributes: Vec<(String, Option<String>)>,
    items: Vec<(String, String)>,
    /// Where a comprehension, a `lambda` or a walrus gives a name another
    /// value.
    shadows: Vec<(std::ops::Range<usize>, String)>,
}

impl Reads {
    fn add(&mut self, expr: &Expr, source: &str) {
        let start = usize::from(expr.range().start());
        let range = start..usize::from(expr.range().end());
        let mut comprehension = |generators: &[ast::Comprehension]| {
            for generator in generators {
                walk_expr(&generator.target, &mut |target| {
                    if let Expr::Name(name) = target {
                        self.shadows.push((range.clone(), name.id.to_string()));
                    }
                });
            }
        };
        match expr {
            Expr::ListComp(made) => comprehension(&made.generators),
            Expr::SetComp(made) => comprehension(&made.generators),
            Expr::DictComp(made) => comprehension(&made.generators),
            Expr::GeneratorExp(made) => comprehension(&made.generators),
            Expr::Lambda(lambda) => {
                for name in argument_names(&lambda.args) {
                    self.shadows.push((range.clone(), name));
                }
            }
            Expr::NamedExpr(named) => {
                if let Expr::Name(name) = named.target.as_ref() {
                    self.shadows
                        .push((range.end..usize::MAX, name.id.to_string()));
                }
            }
            Expr::Name(name) if matches!(name.ctx, ExprContext::Load) => {
                self.names.push((name.id.to_string(), start));
            }
            Expr::Attribute(read) if matches!(read.ctx, ExprContext::Load) => {
                let holder = match read.value.as_ref() {
                    Expr::Name(name) => Some(name.id.to_string()),
                    _ => None,
                };
                self.attributes
                    .push((text(expr, source).to_string(), holder));
            }
            Expr::Subscript(item) => {
                if let Some(Place::Item(name, key)) = item_place(item, source) {
                    self.items.push((name, key));
                }
            }
            // `d.get("n")` reads one item.
            Expr::Call(call) => {
                if let Expr::Attribute(method) = call.func.as_ref()
                    && method.attr.as_str() == "get"
                    && let Expr::Name(name) = method.value.as_ref()
                    && let Some(key @ Expr::Constant(_)) = call.args.first()
                {
                    self.items
                        .push((name.id.to_string(), key_text(key, source)));
                }
            }
            _ => {}
        }
    }

    /// How often the changed value of `name` is mentioned.
    fn mentions(&self, name: &str) -> usize {
        self.names
            .iter()
            .filter(|(read, at)| {
                read == name
                    && !self
                        .shadows
                        .iter()
                        .any(|(range, bound)| bound == name && range.contains(at))
            })
            .count()
    }

    fn holds(&self, place: &Place) -> bool {
        match place {
            Place::Name(name) => self.mentions(name) > 0,
            // The attribute, or the object that has it (`return box`).
            Place::Attribute(text) => {
                self.attributes.iter().any(|(read, _)| read == text)
                    || text.split_once('.').is_some_and(|(object, _)| {
                        let parts = self
                            .attributes
                            .iter()
                            .filter(|(_, holder)| holder.as_deref() == Some(object))
                            .count();
                        self.mentions(object) > parts
                    })
            }
            // Every mention of `d` other than `d["another key"]`.
            Place::Item(name, key) => {
                let others = self
                    .items
                    .iter()
                    .filter(|(held, other)| held == name && other != key)
                    .count();
                self.mentions(name) > others
            }
        }
    }
}

/// The names `body` binds, those of nested scopes included.
pub(super) fn stored_names(body: &[Stmt]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Name(name) = expr
            && matches!(name.ctx, ExprContext::Store)
        {
            names.insert(name.id.to_string());
        }
    });
    names
}

fn argument_names(arguments: &ast::Arguments) -> Vec<String> {
    arguments
        .posonlyargs
        .iter()
        .chain(&arguments.args)
        .chain(&arguments.kwonlyargs)
        .map(|argument| argument.def.arg.to_string())
        .chain(
            arguments
                .vararg
                .iter()
                .map(|argument| argument.arg.to_string()),
        )
        .chain(
            arguments
                .kwarg
                .iter()
                .map(|argument| argument.arg.to_string()),
        )
        .collect()
}

/// The text of a constant key, with one quote style.
fn key_text(key: &Expr, source: &str) -> String {
    text(key, source).replace('"', "'")
}

fn text<'a>(expr: &Expr, source: &'a str) -> &'a str {
    source
        .get(usize::from(expr.range().start())..usize::from(expr.range().end()))
        .unwrap_or_default()
}

fn item_place(item: &ast::ExprSubscript, source: &str) -> Option<Place> {
    match (item.value.as_ref(), item.slice.as_ref()) {
        (Expr::Name(name), key @ Expr::Constant(_)) => {
            Some(Place::Item(name.id.to_string(), key_text(key, source)))
        }
        _ => None,
    }
}

impl Flow<'_> {
    /// What a store to `target` changes, and whether it replaces all of it.
    fn place(&self, target: &Expr) -> Option<(Place, bool)> {
        match target {
            Expr::Name(name) => Some((Place::Name(name.id.to_string()), true)),
            Expr::Attribute(_) => Some((
                Place::Attribute(text(target, self.source).to_string()),
                true,
            )),
            Expr::Subscript(item) => match item_place(item, self.source) {
                Some(place) => Some((place, true)),
                // `d[n] = 0` and `d["a"]["b"] = 0` change a part.
                None => self.place(&item.value).map(|(place, _)| (place, false)),
            },
            _ => None,
        }
    }

    /// Whether a subscript of `target` reads a changed value.
    fn reads_key(&self, target: &Expr) -> bool {
        match target {
            Expr::Subscript(item) => self.reads_expr(&item.slice) || self.reads_key(&item.value),
            _ => false,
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
                let Some((place, whole)) = self.place(target) else {
                    return;
                };
                if changed || self.reads_key(target) {
                    self.changed.insert(place);
                    return;
                }
                if !whole {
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
        self.left.append(&mut self.changed);
    }

    /// The inserted body: everything it binds is changed, and leaving shows.
    fn body(&mut self, body: &[Stmt]) {
        for stmt in body {
            if self.result {
                return;
            }
            match stmt {
                Stmt::Return(_) | Stmt::Raise(_) => self.result = true,
                Stmt::Assert(_) => self.asserts.set(true),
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

    /// `items.append(v)` or `self.items.append(v)` on a value the function
    /// holds.
    fn method(&mut self, call: &ast::ExprCall, changed: bool) {
        let Expr::Attribute(method) = call.func.as_ref() else {
            return;
        };
        if LOGGING.contains(&method.attr.as_str()) {
            return;
        }
        let mut root = method.value.as_ref();
        loop {
            root = match root {
                Expr::Subscript(item) => item.value.as_ref(),
                Expr::Attribute(part) => part.value.as_ref(),
                _ => break,
            };
        }
        let Expr::Name(name) = root else {
            return;
        };
        // `self.save(n)` calls code of the class, not a method of a value.
        let of_class = matches!(name.id.as_str(), "self" | "cls")
            && matches!(method.value.as_ref(), Expr::Name(_));
        if !of_class
            && self.own.contains(name.id.as_str())
            && (changed
                || call.args.iter().any(|value| self.reads_expr(value))
                || call
                    .keywords
                    .iter()
                    .any(|word| self.reads_expr(&word.value)))
            && let Some((place, _)) = self.place(&method.value)
        {
            self.changed.insert(place);
        }
    }

    /// Goes on from every one of `paths` that did not leave.
    fn join(&mut self, paths: Vec<Self>) {
        self.changed.clear();
        self.ended = paths.iter().all(|path| path.ended);
        for path in paths {
            self.result |= path.result;
            self.left.extend(path.left);
            self.caught.extend(path.caught);
            self.changed.extend(path.changed);
        }
    }

    /// `(n := 3)` binds as `n = 3` does. The header it stands in is read after
    /// it, so a mention left of it is not seen.
    fn walruses(&mut self, stmt: &Stmt) {
        let mut found = Vec::new();
        visit_statement_exprs(stmt, &mut |expr| {
            if let Expr::NamedExpr(named) = expr {
                found.push((named.target.as_ref().clone(), self.reads_expr(&named.value)));
            }
        });
        for (target, changed) in found {
            self.bind(&target, changed);
        }
    }

    /// The code after the arm: the old code, which only passes changes on.
    fn rest(&mut self, body: &[Stmt]) {
        for stmt in body {
            if self.result || self.ended {
                return;
            }
            // A `try` fails where a statement inside it does.
            if !binds_a_constant(stmt) && !matches!(stmt, Stmt::Try(_)) {
                self.caught.extend(self.changed.iter().cloned());
            }
            self.walruses(stmt);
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
                    if self.reads_expr(&assign.value) || self.reads_key(&assign.target) {
                        self.bind(&assign.target, true);
                    }
                }
                Stmt::Assert(_) => {
                    if self.reads_all(std::slice::from_ref(stmt)) {
                        self.asserts.set(true);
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
                    self.join(vec![taken, skipped]);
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
                    self.tried(tried, |body| body.rest(&tried.body));
                }
                Stmt::Match(choice) => {
                    if self.reads_expr(&choice.subject) {
                        self.result = true;
                        return;
                    }
                    let mut paths: Vec<Self> = choice
                        .cases
                        .iter()
                        .map(|case| {
                            let mut path = self.clone();
                            path.changed.retain(|place| match place {
                                Place::Name(name) => !pattern_binds_name(&case.pattern, name),
                                _ => true,
                            });
                            path.result = case
                                .guard
                                .as_ref()
                                .is_some_and(|guard| path.reads_expr(guard));
                            path.rest(&case.body);
                            path
                        })
                        .collect();
                    paths.push(self.clone());
                    self.join(paths);
                }
                // A nested function that uses the value carries it on to
                // where it is called for a result.
                Stmt::FunctionDef(function) => {
                    let mut inner = self.clone();
                    inner.left.clear();
                    let bound = argument_names(&function.args);
                    inner.changed.retain(|place| match place {
                        Place::Name(name) => !bound.contains(name),
                        _ => true,
                    });
                    let before = inner.changed.clone();
                    inner.rest(&function.body);
                    inner.changed.extend(inner.left);
                    // The names it binds are its own.
                    let own = stored_names(&function.body);
                    let outer = |place: &Place| match place {
                        Place::Name(name) => !bound.contains(name) && !own.contains(name),
                        _ => true,
                    };
                    if inner.result || inner.changed.difference(&before).any(outer) {
                        self.changed.insert(Place::Name(function.name.to_string()));
                    }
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

    /// `tried`, whose body `run` goes through.
    fn tried(&mut self, tried: &ast::StmtTry, run: impl FnOnce(&mut Self)) {
        let left = std::mem::take(&mut self.left);
        let mut body = self.clone();
        body.caught.clear();
        run(&mut body);
        let mut paths: Vec<Self> = tried
            .handlers
            .iter()
            .map(|handler| {
                let ast::ExceptHandler::ExceptHandler(handler) = handler;
                let mut path = body.clone();
                path.changed.clone_from(&path.caught);
                path.ended = false;
                path.rest(&handler.body);
                path
            })
            .collect();
        body.rest(&tried.orelse);
        paths.push(body);
        self.join(paths);
        self.finally(&tried.finalbody);
        self.left.extend(left);
    }

    /// `finally` runs for the paths that go on and for those on the way out.
    fn finally(&mut self, body: &[Stmt]) {
        let mut leaving = self.clone();
        leaving.changed = std::mem::take(&mut self.left);
        leaving.left.clear();
        leaving.ended = false;
        leaving.rest(body);
        leaving.leave();
        self.rest(body);
        self.result |= leaving.result;
        self.left.extend(leaving.left);
    }

    /// What a call that falls out of the arm goes on with.
    fn go_on(&mut self, after: &[After<'_>]) {
        for part in after {
            match part {
                After::Block(block) => self.rest(block),
                After::Finally(block) => self.finally(block),
                After::Try(inside, tried) if !self.result && !self.ended => {
                    self.tried(tried, |body| body.go_on(inside));
                }
                After::Try(..) => {}
            }
        }
    }

    fn repeat(&mut self, target: Option<&Expr>, body: &[Stmt]) {
        // A value one round computes is read by the next.
        loop {
            let mut round = self.clone();
            if let Some(target) = target {
                round.bind(target, false);
            }
            round.rest(body);
            let known = self.changed.len();
            self.result |= round.result;
            self.left.extend(round.left);
            self.caught.extend(round.caught);
            self.changed.extend(round.changed);
            if self.result || self.changed.len() == known {
                return;
            }
        }
    }
}
