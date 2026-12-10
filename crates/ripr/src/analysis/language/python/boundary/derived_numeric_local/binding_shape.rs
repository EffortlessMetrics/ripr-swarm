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

/// True when the parsed owner stores `local` exactly once and never stores
/// `parameter`, holds no `match` statement, binds neither name through an
/// import, a nested `def` / `class`, an `except .. as`, `global` or
/// `nonlocal`, and the module names no dynamic binding route. False when the
/// module does not parse or the owner is not a module-level or class-level
/// `def`.
pub(super) fn confirms_single_binding(
    owner_source: &str,
    owner: &PythonOwner,
    local: &str,
    parameter: &str,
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
    let watched = |name: &str| name == local || name == parameter;
    let mut refused = false;
    visit_statements(&function.body, &mut |stmt| {
        refused |= match stmt {
            Stmt::Match(_) => true,
            Stmt::Import(import) => import.names.iter().any(|alias| {
                let bound = alias.asname.as_ref().map_or_else(
                    || alias.name.split('.').next().unwrap_or(""),
                    |asname| asname.as_str(),
                );
                watched(bound)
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
            Stmt::Try(block) => handler_binds(&block.handlers, &watched),
            Stmt::TryStar(block) => handler_binds(&block.handlers, &watched),
            _ => false,
        };
    });
    if refused {
        return false;
    }
    let (mut local_stores, mut parameter_stores) = (0usize, 0usize);
    visit_exprs_in_statements(&function.body, &mut |expr| {
        let Expr::Name(name) = expr else {
            return;
        };
        if matches!(name.ctx, ExprContext::Load) {
            return;
        }
        if name.id.as_str() == local {
            local_stores += 1;
        } else if name.id.as_str() == parameter {
            parameter_stores += 1;
        }
    });
    local_stores == 1 && parameter_stores == 0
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
    text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|word| !word.is_empty())
}
