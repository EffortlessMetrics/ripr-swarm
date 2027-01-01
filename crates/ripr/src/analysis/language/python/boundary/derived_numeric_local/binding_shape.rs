//! Syntax-tree confirmation that a derived local is bound exactly once
//! (fourth review on #18214).
//!
//! The line reader behind `owner_binding_lines` reads one physical line at a
//! time, so a target list or import continued over two lines, a `for` target
//! split across lines and a `match` capture pattern rebind the local unseen.
//! The derived-local rule places a call's literal on the local, so it must
//! not trust that reader alone: this check reads the parsed owner and
//! refuses whenever the tree shows any other way the local, the parameter or
//! a builtin could be bound. It only refuses; the line reader still decides
//! what the single binding is.

use crate::analysis::language::python::PythonOwner;
use crate::analysis::language::python::module_constants::{
    visit_exprs_in_statements, visit_statements,
};
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::{SourceText, line_for_range_start};
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Stmt};
use std::path::Path;

/// Words whose presence anywhere in the owner's module means a name can be
/// bound without a binding statement (`builtins.abs = ..`,
/// `globals()["abs"] = ..`, `exec("n = 0")`).
const DYNAMIC_BINDING_WORDS: [&str; 9] = [
    "builtins",
    "__builtins__",
    "globals",
    "locals",
    "vars",
    "exec",
    "eval",
    "setattr",
    "__dict__",
];

/// True when the binding on one-based `binding_line` is a one-line
/// assignment statement of the owner body whose only target is `local`, the
/// parsed owner stores `local` exactly once and never stores `parameter`,
/// holds no `match` statement, binds neither name through an import, a
/// nested `def` / `class`, an `except .. as`, `global` or `nonlocal`, no
/// statement of the module binds one of `builtins`, and the module names no
/// dynamic binding route. False when the module does not parse or the owner
/// is not a module-level or class-level `def`.
pub(super) fn confirms_single_binding(
    owner_source: &str,
    owner: &PythonOwner,
    local: &str,
    parameter: &str,
    binding_line: usize,
    builtins: &[&str],
) -> bool {
    if words(owner_source).any(|word| DYNAMIC_BINDING_WORDS.contains(&word)) {
        return false;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<module>"), owner_source) else {
        return false;
    };
    let text = SourceText::new(owner_source);
    let is_owner = |function: &ast::StmtFunctionDef| {
        function.name.as_str() == owner.name
            && line_for_range_start(&text, function.range) == owner.start_line
    };
    let function = module.body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if is_owner(function) => Some(function),
        Stmt::ClassDef(class) => class.body.iter().find_map(|inner| match inner {
            Stmt::FunctionDef(function) if is_owner(function) => Some(function),
            _ => None,
        }),
        _ => None,
    });
    let Some(function) = function else {
        return false;
    };
    // The binding the line reader selected must be the one assignment the
    // tree holds: a one-line statement of the owner body on that line whose
    // only target is the local. A line inside a docstring that reads like
    // the binding is not a statement, so it selects nothing here.
    let selected = function.body.iter().any(|stmt| {
        let (target, range) = match stmt {
            Stmt::Assign(assign) => match assign.targets.as_slice() {
                [target] => (target, assign.range),
                _ => return false,
            },
            Stmt::AnnAssign(assign) if assign.value.is_some() => {
                (assign.target.as_ref(), assign.range)
            }
            _ => return false,
        };
        matches!(target, Expr::Name(name) if name.id.as_str() == local)
            && line_for_range_start(&text, range) == binding_line
            && owner_source
                .get(usize::from(range.start())..usize::from(range.end()))
                .is_some_and(|statement| !statement.contains('\n'))
    });
    if !selected {
        return false;
    }
    // A builtin the derivation calls must keep its meaning: no statement of
    // the module stores, imports or defines its name.
    let is_builtin = |name: &str| builtins.contains(&name);
    if binds_by_statement(&module.body, &is_builtin) || stores(&module.body, &is_builtin) > 0 {
        return false;
    }
    let watched = |name: &str| name == local || name == parameter;
    let mut has_match = false;
    visit_statements(&function.body, &mut |stmt| {
        has_match |= matches!(stmt, Stmt::Match(_));
    });
    !has_match
        && !binds_by_statement(&function.body, &watched)
        && stores(&function.body, &|name| name == local) == 1
        && stores(&function.body, &|name| name == parameter) == 0
}

/// Whether any statement under `body` binds a watched name without an
/// assignment target: an import, a nested `def` / `class`, an
/// `except .. as`, or a `global` / `nonlocal` declaration. A star import
/// may bind any name.
fn binds_by_statement(body: &[Stmt], watched: &impl Fn(&str) -> bool) -> bool {
    let mut bound = false;
    visit_statements(body, &mut |stmt| {
        bound |= match stmt {
            Stmt::Import(import) => import.names.iter().any(|alias| {
                let name = alias.asname.as_ref().map_or_else(
                    || alias.name.split('.').next().unwrap_or(""),
                    |asname| asname.as_str(),
                );
                watched(name)
            }),
            Stmt::ImportFrom(import) => import.names.iter().any(|alias| {
                alias.name.as_str() == "*"
                    || watched(alias.asname.as_ref().unwrap_or(&alias.name).as_str())
            }),
            Stmt::Global(global) => global.names.iter().any(|name| watched(name.as_str())),
            Stmt::Nonlocal(nonlocal) => nonlocal.names.iter().any(|name| watched(name.as_str())),
            Stmt::FunctionDef(inner) => watched(inner.name.as_str()),
            Stmt::AsyncFunctionDef(inner) => watched(inner.name.as_str()),
            Stmt::ClassDef(inner) => watched(inner.name.as_str()),
            Stmt::Try(block) => handler_binds(&block.handlers, watched),
            Stmt::TryStar(block) => handler_binds(&block.handlers, watched),
            _ => false,
        };
    });
    bound
}

/// How many name expressions under `body` store or delete a watched name.
fn stores(body: &[Stmt], watched: &impl Fn(&str) -> bool) -> usize {
    let mut count = 0usize;
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Name(name) = expr
            && !matches!(name.ctx, ExprContext::Load)
            && watched(name.id.as_str())
        {
            count += 1;
        }
    });
    count
}

fn handler_binds(handlers: &[ast::ExceptHandler], watched: &impl Fn(&str) -> bool) -> bool {
    handlers.iter().any(|handler| {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        handler
            .name
            .as_ref()
            .is_some_and(|name| watched(name.as_str()))
    })
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .filter(|word| !word.is_empty())
}
