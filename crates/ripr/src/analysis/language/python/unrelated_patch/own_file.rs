//! Whether an owner runs only code of its own file (#9098).
//!
//! A patch of `config.rate` changes `fee` when `fee` calls `surcharge` from
//! another file and `surcharge` calls `config.rate`. The owner's file never
//! names `config`, so comparing names cannot see that. This read credits an
//! owner only when nothing in it, or in the functions of its file that it
//! names, can leave the file: a call must be of such a function, of a
//! builtin or of a method the built-in values have. Any other attribute, an
//! imported name, a decorator, a `with`, a nested definition and any other
//! shape refuse.
//!
//! The names those functions read are then every module attribute a patch
//! could change under the owner (#21999).
//!
//! Builtins and operators also run code a value brings along: `map(fs, [x])`
//! calls `fs`, and `t[x]` calls `t.__getitem__`. So every value must start as
//! a literal: the test passes literals, defaults are literals, and a module
//! variable is bound once, at the top level, to an immutable literal.

use super::super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use super::super::source_facts::parse_module_result;
use super::{PythonOwner, PythonTest, expr_full_name};
use rustpython_parser::ast::{self, Constant, Expr, ExprContext, Stmt};
use std::collections::{BTreeMap, BTreeSet};

/// Builtins that can bind or change a name no statement shows.
pub(super) const REBINDING_BUILTINS: &[&str] = &[
    "__import__",
    "delattr",
    "eval",
    "exec",
    "globals",
    "locals",
    "setattr",
    "vars",
];

/// Builtins that run no code of their own beyond their arguments' operators.
/// An exception class is recognized by its name.
pub(super) const BUILTINS: &[&str] = &[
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

/// Methods of strings, numbers and the built-in containers that run no code
/// but that of their arguments. `format`, `format_map` and `encode` are left
/// out: a format field can walk attributes and a codec can be registered.
pub(super) const VALUE_METHODS: &[&str] = &[
    "add",
    "append",
    "capitalize",
    "casefold",
    "copy",
    "count",
    "difference",
    "discard",
    "endswith",
    "extend",
    "find",
    "get",
    "index",
    "insert",
    "intersection",
    "is_integer",
    "isalnum",
    "isalpha",
    "isdecimal",
    "isdigit",
    "isidentifier",
    "islower",
    "isnumeric",
    "isspace",
    "istitle",
    "isupper",
    "items",
    "join",
    "keys",
    "ljust",
    "lower",
    "lstrip",
    "partition",
    "pop",
    "remove",
    "removeprefix",
    "removesuffix",
    "replace",
    "rfind",
    "rindex",
    "rjust",
    "rpartition",
    "rsplit",
    "rstrip",
    "setdefault",
    "sort",
    "split",
    "splitlines",
    "startswith",
    "strip",
    "swapcase",
    "title",
    "union",
    "update",
    "upper",
    "values",
    "zfill",
];

/// Visit every expression of `body` that running it can evaluate. The shared
/// walk leaves out the types of `except` clauses, `case` guards, parameter
/// annotations and lambda defaults.
pub(in super::super) fn every_expr(body: &[Stmt], visit: &mut impl FnMut(&Expr)) {
    walk_every(body, |_| true, visit);
}

/// [`every_expr`] without the parameter annotations that call nothing:
/// `conn: sqlite3.Connection` names a type and runs no code of it.
pub(in super::super) fn every_expr_but_types(body: &[Stmt], visit: &mut impl FnMut(&Expr)) {
    let calls = |expr: &Expr| {
        let mut calls = false;
        every_part(expr, &mut |part| calls |= matches!(part, Expr::Call(_)));
        calls
    };
    walk_every(body, calls, visit);
}

fn walk_every(body: &[Stmt], reads: impl Fn(&Expr) -> bool, visit: &mut impl FnMut(&Expr)) {
    visit_exprs_in_statements(body, &mut |expr| with_defaults(expr, visit));
    visit_statements(body, &mut |stmt| {
        let left_out: Vec<&Expr> = match stmt {
            Stmt::Try(node) => handler_types(&node.handlers).collect(),
            Stmt::TryStar(node) => handler_types(&node.handlers).collect(),
            Stmt::Match(node) => node
                .cases
                .iter()
                .filter_map(|case| case.guard.as_deref())
                .collect(),
            Stmt::FunctionDef(node) => annotations(&node.args).filter(|e| reads(e)).collect(),
            Stmt::AsyncFunctionDef(node) => annotations(&node.args).filter(|e| reads(e)).collect(),
            _ => return,
        };
        for expr in left_out {
            every_part(expr, visit);
        }
    });
}

/// Visit `expr` and every expression in it, lambda defaults included.
pub(super) fn every_part(expr: &Expr, visit: &mut impl FnMut(&Expr)) {
    walk_expr(expr, &mut |expr| with_defaults(expr, visit));
}

fn with_defaults(expr: &Expr, visit: &mut dyn FnMut(&Expr)) {
    visit(expr);
    if let Expr::Lambda(node) = expr {
        for default in defaults(&node.args) {
            walk_expr(default, &mut |expr| with_defaults(expr, visit));
        }
    }
}

fn handler_types(handlers: &[ast::ExceptHandler]) -> impl Iterator<Item = &Expr> {
    handlers
        .iter()
        .filter_map(|ast::ExceptHandler::ExceptHandler(handler)| handler.type_.as_deref())
}

/// The annotations of the named parameters; the shared walk reads the others.
fn annotations(args: &ast::Arguments) -> impl Iterator<Item = &Expr> {
    args.posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .filter_map(|arg| arg.def.annotation.as_deref())
}

/// Every name that `owner` and the functions it runs read, before and after
/// the edit. `None` when any of them may run code outside its file, or when
/// the version before the edit is not known.
pub(super) fn names_run(
    owner: &PythonOwner,
    source: &str,
    old_source: Option<&str>,
    test: &PythonTest,
) -> Option<BTreeSet<String>> {
    let mut names = names_read(owner, source, test)?;
    if !names.contains(&owner.name) {
        return None;
    }
    names.extend(names_read(owner, old_source?, test)?);
    Some(names)
}

/// The names `owner`, a function at the top level of `source`, and the
/// functions it runs read, when they run only code written in `source` and
/// builtins, on values the file itself writes. Empty when `source` binds
/// nothing by the owner's name. A test file that assigns one of the file's
/// names from outside refuses.
fn names_read(owner: &PythonOwner, source: &str, test: &PythonTest) -> Option<BTreeSet<String>> {
    let Ok(ast::Mod::Module(module)) = parse_module_result(&owner.file, source) else {
        return None;
    };
    let assigned = &test.constant_rebinding.attributes;
    let file = File::read(&module.body)?;
    let mut run = Run::default();
    if !file.bound.contains_key(&owner.name) {
        return Some(run.names);
    }
    (!assigned.iter().any(|name| file.bound.contains_key(name))
        && file.function_stays(&owner.name, &mut run))
    .then(|| {
        run.names.append(&mut run.functions);
        run.names
    })
}

/// The owner's file read once for every test: the names it binds before and
/// after the edit, when the owner keeps to it in both versions.
pub(super) struct OwnFile {
    bound: BTreeSet<String>,
}

impl OwnFile {
    pub(super) fn read(owner: &PythonOwner, body: &[Stmt], old_body: &[Stmt]) -> Option<Self> {
        let (file, old) = (File::read(body)?, File::read(old_body)?);
        let stays = |file: &File| file.function_stays(&owner.name, &mut Run::default());
        // An added function has no old version.
        let stayed = !old.bound.contains_key(&owner.name) || stays(&old);
        (stays(&file) && stayed).then(|| Self {
            bound: file
                .bound
                .into_keys()
                .chain(old.bound.into_keys())
                .collect(),
        })
    }

    pub(super) fn stays_for(&self, test: &PythonTest) -> bool {
        let assigned = &test.constant_rebinding.attributes;
        !assigned.iter().any(|name| self.bound.contains(name))
    }
}

/// What a walk from the owner has met.
#[derive(Default)]
struct Run {
    functions: BTreeSet<String>,
    names: BTreeSet<String>,
}

/// Whether the test's body calls `owner` by its name, and only with literals:
/// any other argument can carry code of another file into the owner.
pub(super) fn called_with_literals(owner: &PythonOwner, test: &PythonTest, body: &[Stmt]) -> bool {
    // The name an alias gives the owner would hide a call.
    if test
        .imports
        .iter()
        .any(|import| import.imported == owner.name && import.alias != owner.name)
    {
        return false;
    }
    let (mut uses, mut calls) = (0_usize, 0_usize);
    let mut literal = true;
    every_expr(body, &mut |expr| match expr {
        Expr::Name(node) if node.id.as_str() == owner.name => uses += 1,
        Expr::Attribute(node) if node.attr.as_str() == owner.name => uses += 1,
        Expr::Call(call)
            if expr_full_name(&call.func)
                .is_some_and(|name| name.rsplit('.').next() == Some(owner.name.as_str())) =>
        {
            calls += 1;
            literal &= call.args.iter().all(is_literal)
                && call
                    .keywords
                    .iter()
                    .all(|keyword| keyword.arg.is_some() && is_literal(&keyword.value));
        }
        _ => {}
    });
    literal && calls > 0 && uses == calls
}

/// A number, string, bool or `None`, or a container of those.
fn is_literal(expr: &Expr) -> bool {
    match expr {
        Expr::List(node) => node.elts.iter().all(is_literal),
        Expr::Set(node) => node.elts.iter().all(is_literal),
        Expr::Tuple(node) => node.elts.iter().all(is_literal),
        Expr::Dict(node) => {
            node.keys
                .iter()
                .all(|key| key.as_ref().is_some_and(is_literal))
                && node.values.iter().all(is_literal)
        }
        _ => is_immutable_literal(expr),
    }
}

fn is_immutable_literal(expr: &Expr) -> bool {
    match expr {
        Expr::Constant(_) => true,
        Expr::UnaryOp(node) => matches!(
            node.operand.as_ref(),
            Expr::Constant(value) if matches!(
                value.value,
                Constant::Int(_) | Constant::Float(_) | Constant::Complex { .. }
            )
        ),
        Expr::Tuple(node) => node.elts.iter().all(is_immutable_literal),
        _ => false,
    }
}

struct File<'a> {
    /// The functions defined at the top level.
    functions: BTreeMap<&'a str, &'a ast::StmtFunctionDef>,
    /// The variables one plain top-level assignment sets to an immutable
    /// literal.
    constants: BTreeSet<&'a str>,
    /// How often any scope of the file binds a name, parameters included.
    bound: BTreeMap<String, usize>,
}

impl<'a> File<'a> {
    /// `None` when the file may bind a name in a way this does not read.
    fn read(body: &'a [Stmt]) -> Option<Self> {
        let mut file = Self {
            functions: BTreeMap::new(),
            constants: BTreeSet::new(),
            bound: BTreeMap::new(),
        };
        for stmt in body {
            let (target, value) = match stmt {
                Stmt::FunctionDef(function) => {
                    file.functions.insert(function.name.as_str(), function);
                    continue;
                }
                Stmt::Assign(node) => match node.targets.as_slice() {
                    [target] => (target, node.value.as_ref()),
                    _ => continue,
                },
                Stmt::AnnAssign(node) => match &node.value {
                    Some(value) => (node.target.as_ref(), value.as_ref()),
                    None => continue,
                },
                _ => continue,
            };
            if let Expr::Name(target) = target
                && is_immutable_literal(value)
            {
                file.constants.insert(target.id.as_str());
            }
        }
        let mut opaque = false;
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
            Stmt::Import(node) => bound.extend(node.names.iter().map(|alias| {
                alias.asname.as_ref().map_or_else(
                    || alias.name.split('.').next().unwrap_or_default().to_owned(),
                    ToString::to_string,
                )
            })),
            Stmt::ImportFrom(node) => {
                for alias in &node.names {
                    opaque |= alias.name.as_str() == "*";
                    bound.push(alias.asname.as_ref().unwrap_or(&alias.name).to_string());
                }
            }
            Stmt::Try(node) => {
                for ast::ExceptHandler::ExceptHandler(handler) in &node.handlers {
                    bound.extend(handler.name.iter().map(ToString::to_string));
                }
            }
            // A case pattern binds names no expression shows.
            Stmt::Match(_) | Stmt::TryStar(_) => opaque = true,
            _ => {}
        });
        every_expr(body, &mut |expr| match expr {
            Expr::Name(node) if node.ctx == ExprContext::Store => bound.push(node.id.to_string()),
            Expr::Name(node) => opaque |= REBINDING_BUILTINS.contains(&node.id.as_str()),
            Expr::Lambda(node) => bound.extend(parameters(&node.args)),
            _ => {}
        });
        for name in bound {
            *file.bound.entry(name).or_default() += 1;
        }
        (!opaque).then_some(file)
    }

    fn function_stays(&self, name: &str, run: &mut Run) -> bool {
        if !run.functions.insert(name.to_owned()) {
            return true;
        }
        let Some(function) = self.functions.get(name) else {
            return false;
        };
        if self.bound.get(name) != Some(&1)
            || !function.decorator_list.is_empty()
            || !defaults(&function.args).all(is_literal)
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
        let mut locals: BTreeSet<String> = parameters(&function.args).into_iter().collect();
        let mut exprs: Vec<Expr> = Vec::new();
        every_expr(&function.body, &mut |expr| {
            match expr {
                Expr::Name(node) if node.ctx == ExprContext::Store => {
                    locals.insert(node.id.to_string());
                }
                Expr::Lambda(node) => locals.extend(parameters(&node.args)),
                _ => {}
            }
            exprs.push(expr.clone());
        });
        stays && exprs.iter().all(|expr| self.expr_stays(expr, &locals, run))
    }

    /// Whether this one node keeps to the file; the walk visits its parts.
    fn expr_stays(&self, expr: &Expr, locals: &BTreeSet<String>, run: &mut Run) -> bool {
        match expr {
            Expr::Call(call) => match call.func.as_ref() {
                Expr::Name(func) => {
                    let name = func.id.as_str();
                    self.functions.contains_key(name) || self.is_builtin(name)
                }
                // The walk reads the method's name and its receiver next.
                Expr::Attribute(_) => true,
                _ => false,
            },
            Expr::Name(node) if node.ctx == ExprContext::Load => {
                let name = node.id.as_str();
                run.names.insert(name.to_owned());
                if self.functions.contains_key(name) {
                    return self.function_stays(name, run);
                }
                locals.contains(name)
                    || (self.constants.contains(name) && self.bound.get(name) == Some(&1))
                    || self.is_builtin(name)
            }
            Expr::Lambda(node) => defaults(&node.args).all(is_literal),
            Expr::Attribute(node) => {
                node.ctx == ExprContext::Load && VALUE_METHODS.contains(&node.attr.as_str())
            }
            Expr::Await(_) | Expr::Yield(_) | Expr::YieldFrom(_) => false,
            _ => true,
        }
    }

    fn is_builtin(&self, name: &str) -> bool {
        !self.bound.contains_key(name)
            && (BUILTINS.contains(&name) || name.ends_with("Error") || name.ends_with("Exception"))
    }
}

/// The default values of the parameters.
fn defaults(args: &ast::Arguments) -> impl Iterator<Item = &Expr> {
    args.posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .filter_map(|arg| arg.default.as_deref())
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
