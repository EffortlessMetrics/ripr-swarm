//! Uses of a changed function, anywhere in the workspace, that no caller walk
//! follows.
//!
//! [`super::constant_arithmetic::owner_paths_enumerated`] says that the calls a
//! test spells are every call of the function. The caller walk sees `f(n)` in a
//! plain function. It does not see `REG = {"f": f}`, `map(f, ns)`,
//! `def run(n, fn=f)`, a property that calls `f`, or `from lib import f as go`:
//! a test that goes through one of these passes an input no row spells.

use super::admission::mentions_word;
use super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::module_parse::parse_module_shared;
use super::source_utils::is_test_file;
use super::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Sets `used_otherwise` on each top-level function of a changed file.
pub(super) fn mark_other_uses<'c>(
    owners: &mut [PythonOwner],
    changed: impl Iterator<Item = &'c Path>,
    sources: &HashMap<PathBuf, String>,
    tests: &[PythonTest],
) {
    for file in changed {
        for owner in owners.iter_mut().filter(|owner| {
            owner.file == file
                && owner.class_path.is_empty()
                && owner.owner_kind == Some(OwnerKind::Function)
        }) {
            owner.used_otherwise = sources.iter().any(|(path, source)| {
                mentions_word(source, &owner.name)
                    && used_otherwise(path, source, &owner.name, tests)
            });
        }
    }
}

/// Whether the file uses `name` in a way no walk follows. A file that does not
/// parse may.
fn used_otherwise(file: &Path, source: &str, name: &str, tests: &[PythonTest]) -> bool {
    let Ok(parsed) = parse_module_shared(file, source) else {
        return true;
    };
    let Mod::Module(module) = parsed.as_ref() else {
        return true;
    };
    // The rows read a test file; what it does not collect may still run, as a
    // base class another file inherits.
    let uncollected = |function: &str, body: &[Stmt]| {
        function.starts_with("test")
            && names(body, name).spelled > 0
            && !tests
                .iter()
                .any(|test| test.file == file && test.name == function)
    };
    let test_file = is_test_file(file);
    let mut found = false;
    visit_statements(&module.body, &mut |stmt| {
        found |= match stmt {
            Stmt::FunctionDef(function) => uncollected(&function.name, &function.body),
            Stmt::AsyncFunctionDef(function) => uncollected(&function.name, &function.body),
            Stmt::ImportFrom(import) => {
                !test_file
                    && import.names.iter().any(|alias| {
                        alias.name.as_str() == name
                            && alias
                                .asname
                                .as_ref()
                                .is_some_and(|given| given.as_str() != name)
                    })
            }
            _ => false,
        };
    });
    found || !test_file && module.body.iter().any(|stmt| escapes(stmt, name))
}

/// Whether a statement outside a function, or a function's own line, uses
/// `name`, or a body does more than call it.
fn escapes(stmt: &Stmt, name: &str) -> bool {
    let runs = |stmt: &Stmt| names(std::slice::from_ref(stmt), name).spelled > 0;
    let function = |function: &Stmt, args: &ast::Arguments, body: &[Stmt], decorated: bool| {
        let inside = names(body, name);
        let whole = names(std::slice::from_ref(function), name);
        let parameter = args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
            .any(|parameter| parameter.def.arg.as_str() == name);
        // Its decorators and defaults are read where it is defined.
        !parameter
            && (whole.spelled > inside.spelled
                || inside.spelled > inside.called
                || inside.called > 0 && (decorated || inside.nested))
    };
    match stmt {
        Stmt::FunctionDef(def) => {
            function(stmt, &def.args, &def.body, !def.decorator_list.is_empty())
        }
        Stmt::AsyncFunctionDef(def) => {
            function(stmt, &def.args, &def.body, !def.decorator_list.is_empty())
        }
        Stmt::ClassDef(class) => {
            let mut head = class.clone();
            head.body.clear();
            runs(&Stmt::ClassDef(head)) || class.body.iter().any(|stmt| escapes(stmt, name))
        }
        Stmt::If(branch) => {
            let mut head = branch.clone();
            head.body.clear();
            head.orelse.clear();
            runs(&Stmt::If(head))
                || branch
                    .body
                    .iter()
                    .chain(&branch.orelse)
                    .any(|stmt| escapes(stmt, name))
        }
        Stmt::Try(attempt) => {
            let handlers = attempt.handlers.iter().flat_map(|handler| {
                let ast::ExceptHandler::ExceptHandler(handler) = handler;
                &handler.body
            });
            attempt
                .body
                .iter()
                .chain(handlers)
                .chain(&attempt.orelse)
                .chain(&attempt.finalbody)
                .any(|stmt| escapes(stmt, name))
        }
        _ => runs(stmt),
    }
}

#[derive(Default)]
struct Uses {
    /// Every read of the name, bare or as an attribute of a bare name
    /// (`core.f`).
    spelled: usize,
    /// The reads that are the function of a call.
    called: usize,
    /// Whether the statements hold a nested function or `lambda`, which may
    /// run elsewhere.
    nested: bool,
}

fn names(body: &[Stmt], name: &str) -> Uses {
    let is_name = |expression: &Expr| match expression {
        Expr::Name(read) => read.id.as_str() == name,
        Expr::Attribute(read) => {
            read.attr.as_str() == name
                && matches!(read.value.as_ref(), Expr::Name(module)
                    if !matches!(module.id.as_str(), "self" | "cls"))
        }
        _ => false,
    };
    let mut uses = Uses::default();
    visit_exprs_in_statements(body, &mut |part| {
        uses.spelled += usize::from(is_name(part));
        match part {
            Expr::Call(call) => uses.called += usize::from(is_name(&call.func)),
            Expr::Lambda(_) => uses.nested = true,
            _ => {}
        }
    });
    visit_statements(body, &mut |stmt| {
        uses.nested |= matches!(
            stmt,
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
        );
    });
    uses
}

#[cfg(test)]
mod tests;
