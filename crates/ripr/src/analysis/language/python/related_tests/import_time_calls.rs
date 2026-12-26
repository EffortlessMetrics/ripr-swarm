//! Top-level functions a module calls while it is imported (#18964).
//!
//! A registration helper such as inflection's `_irregular(singular, plural)`
//! is called only by statements written directly at module scope, so every
//! test that imports the module runs it. The weak `helper_owner_call`
//! relation reads such a call as a caller edge from the module's import, so
//! a test that calls an owner of that module is related to the helper with
//! reach-only evidence.
//!
//! The reading is fail-closed. Only a statement written directly in the
//! module body counts, and only an expression statement or a plain
//! (annotated) assignment whose whole value is a call of the bare name. A
//! call under `if __name__ == "__main__":`, `if TYPE_CHECKING:`, a
//! `try`/`except ImportError` fallback, a loop or a `with` block, inside a
//! function or class body, nested in another call's arguments, or written
//! before the `def` is not an import-time call here. A coroutine function is
//! never one: calling it only builds the coroutine. Whether the name still
//! binds the function at the call is checked by the consumer, which requires
//! the helper to be the file's only binding of its name.

use rustpython_parser::ast::{Expr, Stmt};
use std::collections::HashSet;

use super::super::PythonOwner;
use super::HelperCaller;

/// Sorted, de-duplicated names of the top-level `def` functions that a later
/// statement directly in `statements` (a module body) calls by bare name.
pub(in crate::analysis::language::python) fn import_time_called_functions(
    statements: &[Stmt],
) -> Vec<String> {
    // One pass from the end, so each `def` sees the names called after it.
    // Searching the later statements once per `def` made a test module's cost
    // grow with the square of its test count (#17318).
    let mut called_later: HashSet<&str> = HashSet::new();
    let mut names: Vec<String> = Vec::new();
    for stmt in statements.iter().rev() {
        if let Stmt::FunctionDef(def) = stmt
            && called_later.contains(def.name.as_str())
        {
            names.push(def.name.to_string());
        }
        called_later.extend(top_level_call_name(stmt));
    }
    names.sort();
    names.dedup();
    names
}

/// The bare name a module-scope statement calls as its whole value.
fn top_level_call_name(stmt: &Stmt) -> Option<&str> {
    let value = match stmt {
        Stmt::Expr(statement) => statement.value.as_ref(),
        Stmt::Assign(assign) => assign.value.as_ref(),
        Stmt::AnnAssign(assign) => assign.value.as_deref()?,
        _ => return None,
    };
    let Expr::Call(call) = value else {
        return None;
    };
    match call.func.as_ref() {
        Expr::Name(name) => Some(name.id.as_str()),
        _ => None,
    }
}

/// Most same-module owners scanned as import-time callers. A module with more
/// owners withholds the relation rather than scanning every test once per
/// owner, so the finding keeps its earlier reading.
const MAX_IMPORT_TIME_CALLERS: usize = 64;

/// The owners of `owner`'s module through which a test imports that module
/// and so runs its module-level call of `owner` (#18964), apart from the
/// callers the call-edge reading already follows. Empty unless `owner` is
/// called at import time; the consumer has already required it to be the
/// file's only, never rebound, top-level binding of its name.
pub(super) fn import_time_callers<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
    callers: &[HelperCaller<'o>],
) -> Vec<HelperCaller<'o>> {
    if !owner.class_facts.import_time_called {
        return Vec::new();
    }
    let found: Vec<HelperCaller<'o>> = owners
        .iter()
        .filter(|candidate| {
            candidate.file == owner.file
                && candidate.owner_kind.is_some()
                && !candidate.is_module_owner()
                && !std::ptr::eq(*candidate, owner)
                && candidate.name != owner.name
                && !callers
                    .iter()
                    .any(|(seen, _, _)| std::ptr::eq(*seen, *candidate))
        })
        .map(|candidate| (candidate, false, Vec::new()))
        .collect();
    if found.len() > MAX_IMPORT_TIME_CALLERS {
        return Vec::new();
    }
    found
}
