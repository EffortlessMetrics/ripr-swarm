//! Options of a `conftest.py` that are off unless the command line names them
//! (#23303).
//!
//! `parser.addoption("--integration", action="store_true")` gives
//! `config.getoption("--integration")` the value `False` in the project's
//! default run, so a branch of `pytest_collection_modifyitems` that needs the
//! option skips nothing there. The caller still has to look for the option in
//! `addopts`. An option that anything else in the module may set, or that is
//! declared in a form not read here, has no known default.

use super::super::module_constants::visit_exprs_in_statements;
use rustpython_parser::ast::{self, Constant, Expr, ExprContext, Stmt};
use std::collections::BTreeSet;

const DECLARES: &str = "pytest_addoption";

/// The options that are off by default, and the names a hook binds to one.
#[derive(Default)]
pub(super) struct OffOptions {
    /// Flags as declared: `--integration`.
    flags: BTreeSet<String>,
    /// Local names of the hook, each with the flag it reads.
    names: Vec<(String, String)>,
    /// The flags a reading relied on.
    pub(super) used: BTreeSet<String>,
}

impl OffOptions {
    /// Read the options `module` declares and what the hook `body` calls them.
    pub(super) fn read(module: &[Stmt], body: &[Stmt]) -> Self {
        let mut found = Self::default();
        let mut declaring = module.iter().filter_map(|stmt| match stmt {
            Stmt::FunctionDef(def) if def.name.as_str() == DECLARES => Some(def),
            _ => None,
        });
        let (Some(def), None) = (declaring.next(), declaring.next()) else {
            return found;
        };
        found.flags = def
            .body
            .iter()
            .filter_map(off_flag)
            .filter(|flag| !may_be_set(module, flag))
            .collect();
        if found.flags.is_empty() || bindings_of(body, "config") > 0 {
            found.flags.clear();
            return found;
        }
        for stmt in body {
            if let Stmt::Assign(node) = stmt
                && let [Expr::Name(target)] = node.targets.as_slice()
                && let Some(flag) = found.looked_up(&node.value)
                && bindings_of(body, target.id.as_str()) == 1
            {
                found.names.push((target.id.to_string(), flag));
            }
        }
        found
    }

    /// The truth value `test` has while every option read here is off, or None
    /// when it depends on anything else.
    pub(super) fn value(&mut self, test: &Expr, depth: usize) -> Option<bool> {
        if depth > super::selection::MAX_HOOK_DEPTH {
            return None;
        }
        match test {
            Expr::UnaryOp(node) if matches!(node.op, ast::UnaryOp::Not) => {
                self.value(&node.operand, depth + 1).map(|value| !value)
            }
            Expr::BoolOp(node) => {
                // One false operand settles an `and`, one true operand an `or`.
                let settles = matches!(node.op, ast::BoolOp::Or);
                let values: Vec<_> = node
                    .values
                    .iter()
                    .map(|value| self.value(value, depth + 1))
                    .collect();
                if values.contains(&Some(settles)) {
                    Some(settles)
                } else {
                    values
                        .iter()
                        .all(|value| *value == Some(!settles))
                        .then_some(!settles)
                }
            }
            _ => {
                let flag = match test {
                    Expr::Name(name) => self
                        .names
                        .iter()
                        .find(|(bound, _)| bound == name.id.as_str())
                        .map(|(_, flag)| flag.clone()),
                    _ => self.looked_up(test),
                }?;
                self.used.insert(flag);
                Some(false)
            }
        }
    }

    /// The flag of `config.getoption("--integration")`, also inside `bool(..)`.
    fn looked_up(&self, expr: &Expr) -> Option<String> {
        let Expr::Call(call) = expr else {
            return None;
        };
        match call.func.as_ref() {
            Expr::Name(name) if name.id.as_str() == "bool" && call.keywords.is_empty() => {
                match call.args.as_slice() {
                    [inner] => self.looked_up(inner),
                    _ => None,
                }
            }
            Expr::Attribute(attribute)
                if matches!(attribute.attr.as_str(), "getoption" | "getvalue")
                    && matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "config") =>
            {
                let wanted = destination(constant_text(call.args.first()?)?);
                self.flags
                    .iter()
                    .find(|flag| destination(flag) == wanted)
                    .cloned()
            }
            _ => None,
        }
    }
}

/// The name an option's value is stored under.
fn destination(flag: &str) -> String {
    flag.trim_start_matches("--").replace('-', "_")
}

/// The flag of `parser.addoption("--integration", action="store_true")`, with
/// no default or a false one.
fn off_flag(stmt: &Stmt) -> Option<String> {
    let Stmt::Expr(node) = stmt else {
        return None;
    };
    let Expr::Call(call) = node.value.as_ref() else {
        return None;
    };
    if !is_method(call, &["addoption"]) {
        return None;
    }
    let [flag] = call.args.as_slice() else {
        return None;
    };
    let flag = constant_text(flag).filter(|flag| flag.starts_with("--"))?;
    let mut stores_true = false;
    for keyword in &call.keywords {
        match keyword.arg.as_deref()? {
            "action" => stores_true = constant_text(&keyword.value) == Some("store_true"),
            "default" => {
                let Expr::Constant(value) = &keyword.value else {
                    return None;
                };
                if !matches!(value.value, Constant::Bool(false) | Constant::None) {
                    return None;
                }
            }
            "help" => {}
            _ => return None,
        }
    }
    stores_true.then(|| flag.to_owned())
}

fn is_method(call: &ast::ExprCall, names: &[&str]) -> bool {
    matches!(call.func.as_ref(), Expr::Attribute(node) if names.contains(&node.attr.as_str()))
}

/// Whether anything in the module may turn the option on: a write to an
/// attribute of its name, a keyword of that name, `setattr`, or the flag in
/// a string that neither declares the option nor looks it up.
fn may_be_set(module: &[Stmt], flag: &str) -> bool {
    let name = destination(flag);
    let spells = |expr: &Expr| {
        constant_text(expr).is_some_and(|text| {
            let text = text.trim();
            text.starts_with('-') && text.contains(flag)
        })
    };
    let (mut set, mut spelled, mut read, mut declared) = (false, 0usize, 0usize, 0usize);
    visit_exprs_in_statements(module, &mut |expr| match expr {
        Expr::Attribute(node) => {
            set |= node.ctx != ExprContext::Load && node.attr.as_str() == name
                || matches!(node.attr.as_str(), "set_defaults" | "__dict__");
        }
        Expr::Name(node) => set |= matches!(node.id.as_str(), "setattr" | "vars"),
        Expr::Constant(_) => spelled += usize::from(spells(expr)),
        Expr::Call(call) => {
            set |= call
                .keywords
                .iter()
                .any(|keyword| keyword.arg.as_deref() == Some(name.as_str()));
            let named = call.args.iter().filter(|arg| spells(arg)).count();
            if is_method(call, &["addoption"]) {
                declared += named;
            } else if is_method(call, &["getoption", "getvalue"]) {
                read += named;
            }
        }
        _ => {}
    });
    set || declared != 1 || spelled != declared + read
}

fn constant_text(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Constant(node) => node.value.as_str().map(String::as_str),
        _ => None,
    }
}

/// The places where the hook binds `name`.
fn bindings_of(body: &[Stmt], name: &str) -> usize {
    let mut bound = 0usize;
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Name(node) = expr
            && node.id.as_str() == name
            && node.ctx != ExprContext::Load
        {
            bound += 1;
        }
    });
    bound
}
