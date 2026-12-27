//! What one piece of setup code writes, calls and binds.

use super::super::super::fixture_substitution::ANY_FIXTURE;
use super::super::super::module_constants::{
    visit_exprs_in_statements, visit_statements, walk_expr,
};
use super::super::{Replaced, callee_text, is_python_identifier_char};
use rustpython_parser::ast::{self, Constant, Expr, Stmt};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct CodeFacts {
    pub(super) replaced: Replaced,
    pub(super) calls: Vec<Call>,
    /// `(alias, name)` for each name bound to another one: an assignment, a
    /// loop over a tuple of names, a parameter's default.
    pub(super) aliases: Vec<(String, String)>,
    pub(super) parameters: Vec<String>,
    /// Fixtures it asks `getfixturevalue` for.
    pub(super) requests: Vec<String>,
}

pub(super) struct Call {
    pub(super) callee: String,
    /// The names it hands over: bare ones, last names of dotted ones, those in
    /// a literal container and, in a call made only for its effect, the words
    /// of its strings. Empty for a call inside another expression.
    pub(super) handed: Vec<String>,
}

/// Where a call stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CallUse {
    /// A whole statement or `with` item, so it runs only for its effect.
    Effect,
    /// The whole value of an assignment, `return` or `yield`. Its strings are
    /// read as data (`TEXT = dedent("Stats ..")`).
    Value,
    /// Part of another expression.
    Nested,
}

impl CodeFacts {
    /// Read `stmt`; `in_method` when its `self` or `cls` is a test object.
    pub(super) fn read(&mut self, stmt: &Stmt, in_method: bool) {
        let suite = std::slice::from_ref(stmt);
        self.replaced.read(suite, in_method);
        visit_statements(suite, &mut |stmt| match stmt {
            Stmt::Expr(statement) => self.read_whole(&statement.value, CallUse::Effect),
            Stmt::Assign(assign) => {
                self.read_whole(&assign.value, CallUse::Value);
                for target in &assign.targets {
                    self.bind(target, &assign.value);
                }
            }
            Stmt::AnnAssign(assign) => {
                if let Some(value) = &assign.value {
                    self.read_whole(value, CallUse::Value);
                    self.bind(&assign.target, value);
                }
            }
            Stmt::Return(statement) => {
                if let Some(value) = &statement.value {
                    self.read_whole(value, CallUse::Value);
                }
            }
            Stmt::For(stmt) => self.bind_each(&stmt.target, &stmt.iter),
            Stmt::With(stmt) => {
                for item in &stmt.items {
                    self.read_whole(&item.context_expr, CallUse::Effect);
                }
            }
            Stmt::AsyncWith(stmt) => {
                for item in &stmt.items {
                    self.read_whole(&item.context_expr, CallUse::Effect);
                }
            }
            _ => {}
        });
        visit_exprs_in_statements(suite, &mut |expr| match expr {
            Expr::Call(call) => {
                self.push_call(call, CallUse::Nested);
                self.read_request(call);
            }
            Expr::NamedExpr(named) => self.bind(&named.target, &named.value),
            Expr::ListComp(comp) => self.bind_generators(&comp.generators),
            Expr::SetComp(comp) => self.bind_generators(&comp.generators),
            Expr::DictComp(comp) => self.bind_generators(&comp.generators),
            Expr::GeneratorExp(comp) => self.bind_generators(&comp.generators),
            _ => {}
        });
    }

    /// Read the calls of an `if` condition, whose suites are read apart.
    pub(super) fn read_condition(&mut self, test: &Expr) {
        walk_expr(test, &mut |expr| {
            if let Expr::Call(call) = expr {
                self.push_call(call, CallUse::Nested);
            }
        });
    }

    /// Read a function's parameters, with the names their defaults bind.
    pub(super) fn read_parameters(&mut self, args: &ast::Arguments) {
        for arg in args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
        {
            let name = arg.def.arg.to_string();
            for value in arg.default.iter().flat_map(|default| names_in(default)) {
                self.aliases.push((name.clone(), value));
            }
            self.parameters.push(name);
        }
        for arg in [&args.vararg, &args.kwarg].into_iter().flatten() {
            self.parameters.push(arg.arg.to_string());
        }
    }

    /// The parameters and the names bound to them.
    pub(super) fn names_of_parameters(&self) -> BTreeSet<&str> {
        let mut own: BTreeSet<&str> = self.parameters.iter().map(String::as_str).collect();
        loop {
            let before = own.len();
            for (alias, value) in &self.aliases {
                if own.contains(value.as_str()) {
                    own.insert(alias);
                }
            }
            if own.len() == before {
                return own;
            }
        }
    }

    /// The calls that are the whole of `value`.
    fn read_whole(&mut self, value: &Expr, call_use: CallUse) {
        match value {
            Expr::Call(call) => self.push_call(call, call_use),
            Expr::Await(awaited) => self.read_whole(&awaited.value, call_use),
            Expr::YieldFrom(yielded) => self.read_whole(&yielded.value, call_use),
            Expr::Yield(yielded) => {
                if let Some(value) = &yielded.value {
                    self.read_whole(value, CallUse::Value);
                }
            }
            Expr::ListComp(comp) => self.read_whole(&comp.elt, call_use),
            Expr::SetComp(comp) => self.read_whole(&comp.elt, call_use),
            _ => {}
        }
    }

    fn bind(&mut self, target: &Expr, value: &Expr) {
        match (target, value) {
            (Expr::Name(name), value) => {
                let alias = name.id.to_string();
                self.aliases.extend(
                    names_in(value)
                        .into_iter()
                        .map(|value| (alias.clone(), value)),
                );
            }
            (
                Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }),
                value,
            ) => match value {
                Expr::Tuple(ast::ExprTuple { elts: values, .. })
                | Expr::List(ast::ExprList { elts: values, .. })
                    if values.len() == elts.len() =>
                {
                    for (target, value) in elts.iter().zip(values) {
                        self.bind(target, value);
                    }
                }
                value => {
                    for target in elts {
                        self.bind(target, value);
                    }
                }
            },
            (Expr::Starred(starred), value) => self.bind(&starred.value, value),
            _ => {}
        }
    }

    /// Bind a loop's target to each element of its iterable.
    fn bind_each(&mut self, target: &Expr, iterable: &Expr) {
        match iterable {
            Expr::Tuple(ast::ExprTuple { elts, .. })
            | Expr::List(ast::ExprList { elts, .. })
            | Expr::Set(ast::ExprSet { elts, .. }) => {
                for value in elts {
                    self.bind(target, value);
                }
            }
            iterable => self.bind(target, iterable),
        }
    }

    fn bind_generators(&mut self, generators: &[ast::Comprehension]) {
        for generator in generators {
            self.bind_each(&generator.target, &generator.iter);
        }
    }

    fn read_request(&mut self, call: &ast::ExprCall) {
        let asks = matches!(call.func.as_ref(), Expr::Attribute(attribute) if attribute.attr.as_str() == "getfixturevalue");
        if asks {
            self.requests.push(match call.args.first() {
                Some(Expr::Constant(ast::ExprConstant {
                    value: Constant::Str(name),
                    ..
                })) => name.clone(),
                _ => ANY_FIXTURE.to_string(),
            });
        }
    }

    fn push_call(&mut self, call: &ast::ExprCall, call_use: CallUse) {
        let Some(callee) = callee_text(&call.func) else {
            return;
        };
        let last = callee.rsplit('.').next().unwrap_or(&callee);
        let reads =
            call_use == CallUse::Nested || names_a_class(last) || last.starts_with("assert");
        let mut handed = Vec::new();
        for argument in call
            .args
            .iter()
            .chain(call.keywords.iter().map(|keyword| &keyword.value))
            .filter(|_| !reads)
        {
            handed.extend(names_in(argument));
            if call_use == CallUse::Effect
                && let Expr::Constant(constant) = argument
                && let Constant::Str(text) = &constant.value
            {
                handed.extend(
                    text.split(|ch: char| !is_python_identifier_char(ch))
                        .filter(|word| !word.is_empty())
                        .map(str::to_string),
                );
            }
        }
        self.calls.push(Call { callee, handed });
    }
}

/// `CLIENT = Client(Stats)` builds an object from the class.
fn names_a_class(name: &str) -> bool {
    name.trim_start_matches('_')
        .starts_with(|ch: char| ch.is_uppercase())
}

/// The names `expr` holds: itself, the last name of a dotted one, or those of
/// a literal container.
pub(super) fn names_in(expr: &Expr) -> Vec<String> {
    match expr {
        Expr::Name(name) => vec![name.id.to_string()],
        Expr::Attribute(attribute) => vec![attribute.attr.to_string()],
        Expr::Starred(starred) => names_in(&starred.value),
        Expr::Tuple(ast::ExprTuple { elts, .. })
        | Expr::List(ast::ExprList { elts, .. })
        | Expr::Set(ast::ExprSet { elts, .. }) => elts.iter().flat_map(names_in).collect(),
        Expr::Dict(dict) => dict.values.iter().flat_map(names_in).collect(),
        _ => Vec::new(),
    }
}

pub(super) fn is_false(expr: &Expr) -> bool {
    matches!(expr, Expr::Constant(constant) if constant.value == Constant::Bool(false))
}
