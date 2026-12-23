//! Whether an owner runs only code of its own file (#9098).
//!
//! A patch of `config.rate` changes `fee` when `fee` calls `surcharge` from
//! another file and `surcharge` calls `config.rate`. The owner's file never
//! names `config`, so comparing names cannot see that. This read credits an
//! owner only when nothing in it, or in the functions of its file that it
//! names, can leave the file: a call must be of such a function or of a
//! builtin. An attribute, an imported name, a decorator, a `with`, a nested
//! definition and any other shape refuse.

use super::super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use super::super::source_facts::parse_module_result;
use super::PythonOwner;
use rustpython_parser::ast::{self, Expr, ExprContext, Stmt};
use std::collections::{BTreeMap, BTreeSet};

/// Builtins that run no code of their own beyond their arguments' operators.
/// An exception class is recognized by its name.
const BUILTINS: &[&str] = &[
    "abs",
    "all",
    "any",
    "bin",
    "bool",
    "chr",
    "dict",
    "divmod",
    "enumerate",
    "filter",
    "float",
    "frozenset",
    "hex",
    "int",
    "isinstance",
    "len",
    "list",
    "map",
    "max",
    "min",
    "oct",
    "ord",
    "pow",
    "range",
    "repr",
    "reversed",
    "round",
    "set",
    "sorted",
    "str",
    "sum",
    "tuple",
    "zip",
];

/// Whether `owner`, a function at the top level of `source`, runs only code
/// written in `source` and builtins.
pub(super) fn stays_in_own_file(owner: &PythonOwner, source: &str) -> bool {
    let Ok(ast::Mod::Module(module)) = parse_module_result(&owner.file, source) else {
        return false;
    };
    File::read(&module.body)
        .is_some_and(|file| file.function_stays(&owner.name, &mut BTreeSet::new()))
}

struct File<'a> {
    /// The functions defined at the top level.
    functions: BTreeMap<&'a str, &'a ast::StmtFunctionDef>,
    /// How often any scope of the file binds a name, parameters included.
    bound: BTreeMap<String, usize>,
    /// The names an import binds, in any scope.
    imported: BTreeSet<&'a str>,
    /// The top-level statements, for the value of a module variable.
    body: &'a [Stmt],
}

impl<'a> File<'a> {
    /// `None` when a star import may bind any name.
    fn read(body: &'a [Stmt]) -> Option<Self> {
        let mut file = Self {
            functions: BTreeMap::new(),
            bound: BTreeMap::new(),
            imported: BTreeSet::new(),
            body,
        };
        for stmt in body {
            if let Stmt::FunctionDef(function) = stmt {
                file.functions.insert(function.name.as_str(), function);
            }
        }
        for name in imported_names(body) {
            if name == "*" {
                return None;
            }
            file.imported.insert(name);
        }
        let mut bound: Vec<String> = Vec::new();
        visit_statements(body, &mut |stmt| match stmt {
            Stmt::FunctionDef(node) => {
                bound.push(node.name.to_string());
                bound.extend(parameters(&node.args));
            }
            Stmt::AsyncFunctionDef(node) => {
                bound.push(node.name.to_string());
                bound.extend(parameters(&node.args));
            }
            Stmt::ClassDef(node) => bound.push(node.name.to_string()),
            _ => {}
        });
        visit_exprs_in_statements(body, &mut |expr| match expr {
            Expr::Name(node) if node.ctx == ExprContext::Store => bound.push(node.id.to_string()),
            Expr::Lambda(node) => bound.extend(parameters(&node.args)),
            _ => {}
        });
        for name in bound {
            *file.bound.entry(name).or_default() += 1;
        }
        Some(file)
    }

    fn function_stays(&self, name: &str, seen: &mut BTreeSet<String>) -> bool {
        if !seen.insert(name.to_owned()) {
            return true;
        }
        let Some(function) = self.functions.get(name) else {
            return false;
        };
        if self.bound.get(name) != Some(&1)
            || self.imported.contains(name)
            || !function.decorator_list.is_empty()
        {
            return false;
        }
        let mut stays = true;
        visit_statements(&function.body, &mut |stmt| {
            stays &= matches!(
                stmt,
                Stmt::Return(_)
                    | Stmt::Assign(_)
                    | Stmt::AugAssign(_)
                    | Stmt::AnnAssign(_)
                    | Stmt::For(_)
                    | Stmt::While(_)
                    | Stmt::If(_)
                    | Stmt::Raise(_)
                    | Stmt::Try(_)
                    | Stmt::Assert(_)
                    | Stmt::Expr(_)
                    | Stmt::Pass(_)
                    | Stmt::Break(_)
                    | Stmt::Continue(_)
            );
        });
        let mut exprs: Vec<Expr> = Vec::new();
        visit_exprs_in_statements(&function.body, &mut |expr| exprs.push(expr.clone()));
        stays && exprs.iter().all(|expr| self.expr_stays(expr, seen))
    }

    /// Whether this one node keeps to the file; the walk visits its parts.
    fn expr_stays(&self, expr: &Expr, seen: &mut BTreeSet<String>) -> bool {
        match expr {
            Expr::Call(call) => match call.func.as_ref() {
                Expr::Name(func) => {
                    let name = func.id.as_str();
                    self.functions.contains_key(name) || self.is_builtin(name)
                }
                _ => false,
            },
            Expr::Name(node) if node.ctx == ExprContext::Load => {
                let name = node.id.as_str();
                if self.functions.contains_key(name) {
                    return self.function_stays(name, seen);
                }
                if self.bound.contains_key(name) {
                    return !self.imported.contains(name) && self.variable_stays(name, seen);
                }
                self.is_builtin(name)
            }
            Expr::Attribute(_) | Expr::Await(_) | Expr::Yield(_) | Expr::YieldFrom(_) => false,
            _ => true,
        }
    }

    fn is_builtin(&self, name: &str) -> bool {
        !self.bound.contains_key(name)
            && !self.imported.contains(name)
            && (BUILTINS.contains(&name) || name.ends_with("Error") || name.ends_with("Exception"))
    }

    /// Whether every value the top level gives the variable `name` keeps to
    /// the file: an object built elsewhere brings its own operators.
    fn variable_stays(&self, name: &str, seen: &mut BTreeSet<String>) -> bool {
        if !seen.insert(format!("={name}")) {
            return true;
        }
        self.body.iter().all(|stmt| {
            let (targets, value) = match stmt {
                Stmt::Assign(node) => (node.targets.iter().collect::<Vec<_>>(), Some(&node.value)),
                Stmt::AnnAssign(node) => (vec![&*node.target], node.value.as_ref()),
                Stmt::AugAssign(node) => (vec![&*node.target], Some(&node.value)),
                Stmt::ClassDef(node) => return node.name.as_str() != name,
                _ => return true,
            };
            let mut binds = false;
            for target in targets {
                walk_expr(target, &mut |expr| {
                    binds |= matches!(expr, Expr::Name(node) if node.id.as_str() == name);
                });
            }
            let Some(value) = value.filter(|_| binds) else {
                return true;
            };
            let mut exprs: Vec<Expr> = Vec::new();
            walk_expr(value, &mut |expr| exprs.push(expr.clone()));
            exprs.iter().all(|expr| self.expr_stays(expr, seen))
        })
    }
}

fn imported_names(body: &[Stmt]) -> Vec<&str> {
    let mut names = Vec::new();
    let mut pending: Vec<&Stmt> = body.iter().collect();
    while let Some(stmt) = pending.pop() {
        match stmt {
            Stmt::Import(node) => {
                for alias in &node.names {
                    names.push(alias.asname.as_ref().map_or_else(
                        || alias.name.split('.').next().unwrap_or(&alias.name),
                        |name| name.as_str(),
                    ));
                }
            }
            Stmt::ImportFrom(node) => {
                for alias in &node.names {
                    names.push(alias.asname.as_ref().unwrap_or(&alias.name).as_str());
                }
            }
            Stmt::FunctionDef(node) => pending.extend(&node.body),
            Stmt::AsyncFunctionDef(node) => pending.extend(&node.body),
            Stmt::ClassDef(node) => pending.extend(&node.body),
            Stmt::If(node) => pending.extend(node.body.iter().chain(&node.orelse)),
            Stmt::For(node) => pending.extend(node.body.iter().chain(&node.orelse)),
            Stmt::While(node) => pending.extend(node.body.iter().chain(&node.orelse)),
            Stmt::With(node) => pending.extend(&node.body),
            Stmt::Try(node) => {
                pending.extend(node.body.iter().chain(&node.orelse).chain(&node.finalbody));
                for ast::ExceptHandler::ExceptHandler(handler) in &node.handlers {
                    pending.extend(&handler.body);
                }
            }
            _ => {}
        }
    }
    names
}

fn parameters(args: &ast::Arguments) -> Vec<String> {
    args.posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .map(|arg| arg.def.arg.to_string())
        .chain(
            args.vararg
                .iter()
                .chain(&args.kwarg)
                .map(|arg| arg.arg.to_string()),
        )
        .collect()
}
