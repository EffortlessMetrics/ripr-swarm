//! Imports of a test file that stand in a `try`, `if` or `with` (#23274).
//!
//! ```python
//! try:
//!     from pkg import core
//! except ImportError:
//!     core = None
//! ```
//!
//! A test that calls `core.limit(10)` can only pass when the import ran, so
//! the file is read as if the import stood alone. A block that binds the name
//! to anything the test could call instead stays as it is written, and so does
//! one that may skip the file or that other code asks about.

use super::expr_full_name;
use super::module_constants::walk_expr;
use super::reexports::{import_binding, stmt_binds};
use rustpython_parser::ast::{self, Constant, Expr, Stmt};

/// `body` with those imports in place of their blocks.
pub(super) fn with_guarded_imports_open(source: &str, body: Vec<Stmt>) -> Vec<Stmt> {
    if !body.iter().any(is_block) {
        return body;
    }
    body.into_iter()
        .flat_map(|statement| opened(source, &statement).unwrap_or_else(|| vec![statement]))
        .collect()
}

fn is_block(statement: &Stmt) -> bool {
    matches!(statement, Stmt::Try(_) | Stmt::If(_) | Stmt::With(_))
}

/// The statements to read in place of `statement`.
fn opened(source: &str, statement: &Stmt) -> Option<Vec<Stmt>> {
    match statement {
        Stmt::If(branch) if all_imports(&branch.body) && !branch.body.iter().any(is_runner) => {
            if is_type_checking(&branch.test) {
                return Some(branch.orelse.clone());
            }
            (branch.orelse.is_empty()
                && !matches!(*branch.test, Expr::Constant(_))
                && !calls_code(&branch.test))
            .then(|| branch.body.clone())
        }
        Stmt::Try(tried)
            if all_imports(&tried.body)
                && tried.orelse.is_empty()
                && tried.finalbody.is_empty()
                && tried
                    .handlers
                    .iter()
                    .all(|handler| only_replaces_a_failed_import(source, handler, &tried.body)) =>
        {
            Some(tried.body.clone())
        }
        Stmt::With(with)
            if with
                .items
                .iter()
                .all(|item| item.optional_vars.is_none() && is_quiet(&item.context_expr)) =>
        {
            let (imports, others): (Vec<&Stmt>, Vec<&Stmt>) =
                with.body.iter().partition(|inner| is_import(inner));
            let only_filters = others
                .iter()
                .all(|inner| matches!(inner, Stmt::Expr(alone) if is_quiet(&alone.value)));
            (only_filters && !imports.is_empty()).then(|| imports.into_iter().cloned().collect())
        }
        _ => None,
    }
}

/// An import under the names of the module. `from pkg.core import limit as
/// real` in a block often stands beside a stand-in called `limit`.
fn is_import(statement: &Stmt) -> bool {
    match statement {
        Stmt::Import(_) => true,
        Stmt::ImportFrom(import) => import
            .names
            .iter()
            .all(|alias| alias.asname.as_ref().is_none_or(|name| *name == alias.name)),
        _ => false,
    }
}

/// `unittest` or `pytest`: what a skip under an unknown condition means is
/// decided where the skip is read.
fn is_runner(statement: &Stmt) -> bool {
    bound_names(statement)
        .any(|(_, module)| matches!(module.split('.').next(), Some("unittest" | "pytest")))
}

fn all_imports(body: &[Stmt]) -> bool {
    !body.is_empty() && body.iter().all(is_import)
}

/// `TYPE_CHECKING`, plain or as a member of `typing`.
fn is_type_checking(test: &Expr) -> bool {
    expr_full_name(test).is_some_and(|name| name.rsplit('.').next() == Some("TYPE_CHECKING"))
}

/// Whether an `if` runs code of the project or a package when the file loads
/// (`if limit(1) != 2:`), which the import alone would hide.
fn calls_code(test: &Expr) -> bool {
    let mut found = false;
    walk_expr(test, &mut |part| {
        if let Expr::Call(call) = part {
            let callee = expr_full_name(&call.func).unwrap_or_default();
            let root = callee.split('.').next().unwrap_or_default();
            found |= !matches!(root, "sys" | "os" | "platform" | "importlib" | "find_spec");
        }
    });
    found
}

/// A call that sets warning filters, or a context that ends with the block.
fn is_quiet(expr: &Expr) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };
    expr_full_name(&call.func).is_some_and(|name| {
        matches!(
            name.rsplit('.').next(),
            Some(
                "catch_warnings" | "simplefilter" | "filterwarnings" | "warns" | "deprecated_call"
            )
        )
    })
}

/// Whether `handler` runs only when an import of `tried` fails, and leaves the
/// names of `tried` with nothing a test could call in their place: `None`, or
/// the same module under a shorter path (`from core import limit`).
fn only_replaces_a_failed_import(
    source: &str,
    handler: &ast::ExceptHandler,
    tried: &[Stmt],
) -> bool {
    let ast::ExceptHandler::ExceptHandler(handler) = handler;
    let is_import_error = |expr: &Expr| {
        matches!(
            expr_full_name(expr).as_deref(),
            Some("ImportError" | "ModuleNotFoundError")
        )
    };
    let caught = match handler.type_.as_deref() {
        Some(Expr::Tuple(types)) => types.elts.iter().all(is_import_error),
        Some(caught) => is_import_error(caught),
        None => false,
    };
    caught
        && handler.name.is_none()
        && handler.body.iter().all(|statement| match statement {
            Stmt::Pass(_) => true,
            Stmt::Assign(assign) => {
                let [Expr::Name(name)] = assign.targets.as_slice() else {
                    return false;
                };
                let nothing = matches!(assign.value.as_ref(), Expr::Constant(value)
                    if matches!(value.value, Constant::None));
                // `HAS_CORE = False` speaks of the import: the block stays.
                let bound = tried
                    .iter()
                    .any(|statement| stmt_binds(statement, name.id.as_str(), true));
                nothing && bound && !is_asked_about(source, name.id.as_str())
            }
            // `from .pkg.core import limit` finds a file beside the test.
            Stmt::ImportFrom(import) if import.level.is_some_and(|level| level.to_usize() > 0) => {
                false
            }
            fallback if is_import(fallback) => bound_names(fallback).all(|(name, module)| {
                tried
                    .iter()
                    .flat_map(bound_names)
                    .any(|(tried_name, tried_module)| {
                        name == tried_name && is_same_module(&module, &tried_module)
                    })
            }),
            _ => false,
        })
}

/// `core` is `pkg.core` from inside the package; `stubs.core` is another file.
fn is_same_module(one: &str, other: &str) -> bool {
    let ends_with = |whole: &str, end: &str| {
        whole
            .strip_suffix(end)
            .is_some_and(|before| before.is_empty() || before.ends_with('.'))
    };
    ends_with(one, other) || ends_with(other, one)
}

/// The names an import binds, each with the module it comes from.
fn bound_names(statement: &Stmt) -> impl Iterator<Item = (String, String)> + '_ {
    let plain = match statement {
        Stmt::Import(import) => import.names.as_slice(),
        _ => &[],
    };
    let from = match statement {
        Stmt::ImportFrom(import) => Some(import),
        _ => None,
    };
    plain
        .iter()
        .map(|alias| (import_binding(alias).to_string(), alias.name.to_string()))
        .chain(from.into_iter().flat_map(|import| {
            let module = import.module.as_deref().unwrap_or_default().to_string();
            import.names.iter().map(move |alias| {
                (
                    alias.asname.as_ref().unwrap_or(&alias.name).to_string(),
                    // `from . import core` names the module last.
                    if module.is_empty() {
                        alias.name.to_string()
                    } else {
                        module.clone()
                    },
                )
            })
        }))
}

/// Whether the file asks if `name` was imported: `skipif(core is None)`.
fn is_asked_about(source: &str, name: &str) -> bool {
    [
        format!("{name} is "),
        format!("not {name}"),
        format!("if {name}"),
        format!("{name} =="),
        format!("{name} !="),
        format!("bool({name})"),
        format!("skipif({name}"),
    ]
    .iter()
    .any(|asked| source.contains(asked.as_str()))
}
