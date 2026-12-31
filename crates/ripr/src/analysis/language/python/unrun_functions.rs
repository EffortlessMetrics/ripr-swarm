//! Functions of a test file that nothing in the file runs (#23177).
//!
//! ```python
//! def check():            # no test calls it
//!     assert total(3) == 6
//!
//! def test_total():
//!     assert total(2) == 4
//! ```
//!
//! `total(3)` is written in the file and is no input of a test. Such a
//! function has its `def` as the only mention of its name, has no decorator,
//! and is no name that pytest, unittest or Python itself calls.

use super::module_constants::visit_exprs_in_statements;
use rustpython_parser::ast::{Expr, Stmt};
use rustpython_parser::{Mode, Tok, lexer::lex};
use std::collections::{BTreeMap, BTreeSet};

/// Names whose use can run a function that no other name spells.
const DYNAMIC: [&str; 11] = [
    "__dict__",
    "__subclasses__",
    "dir",
    "eval",
    "exec",
    "getattr",
    "getmembers",
    "globals",
    "inspect",
    "locals",
    "vars",
];

/// The names of those functions. Another file may still call one.
pub(super) fn unrun_functions(source: &str, module: &[Stmt]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for statement in module {
        match statement {
            Stmt::ClassDef(class)
                if class.decorator_list.is_empty()
                    && class.keywords.is_empty()
                    && class.bases.iter().all(is_test_case) =>
            {
                found.extend(class.body.iter().filter_map(plain_function));
            }
            statement => found.extend(plain_function(statement)),
        }
    }
    if found.is_empty() {
        return found;
    }
    let Some(spelled) = spelled_names(source) else {
        return BTreeSet::new();
    };
    if DYNAMIC.iter().any(|name| spelled.contains_key(*name)) {
        return BTreeSet::new();
    }
    found.retain(|name| spelled.get(name) == Some(&1));
    found
}

/// Whether `statement` is a function in the test body `body` that nothing in
/// the body names.
pub(super) fn is_unrun(statement: &Stmt, body: &[Stmt]) -> bool {
    let (name, decorators) = match statement {
        Stmt::FunctionDef(inner) => (&inner.name, &inner.decorator_list),
        Stmt::AsyncFunctionDef(inner) => (&inner.name, &inner.decorator_list),
        _ => return false,
    };
    let mut named = !decorators.is_empty();
    visit_exprs_in_statements(body, &mut |part| {
        if let Expr::Name(part) = part {
            named |=
                part.id == *name || matches!(part.id.as_str(), "locals" | "vars" | "eval" | "exec");
        }
    });
    !named
}

/// The statements of a test without those functions.
pub(super) fn run_statements(body: &[Stmt]) -> Vec<Stmt> {
    body.iter()
        .filter(|statement| !is_unrun(statement, body))
        .cloned()
        .collect()
}

fn is_test_case(base: &Expr) -> bool {
    match base {
        Expr::Name(name) => matches!(name.id.as_str(), "TestCase" | "object"),
        Expr::Attribute(attribute) => {
            attribute.attr.as_str() == "TestCase"
                && matches!(attribute.value.as_ref(), Expr::Name(root) if root.id.as_str() == "unittest")
        }
        _ => false,
    }
}

/// The name of an undecorated function that no runner calls by its name.
fn plain_function(statement: &Stmt) -> Option<String> {
    let (name, decorators) = match statement {
        Stmt::FunctionDef(function) => (&function.name, &function.decorator_list),
        Stmt::AsyncFunctionDef(function) => (&function.name, &function.decorator_list),
        _ => return None,
    };
    let name = name.as_str();
    let called_by_name = name.starts_with("__")
        || name.starts_with("test")
        || name.starts_with("pytest_")
        || matches!(name, "load_tests" | "runTest" | "run" | "debug" | "id")
        || super::admission::is_lifecycle_hook(name);
    (decorators.is_empty() && !called_by_name).then(|| name.to_string())
}

/// How often the file spells each word, as a name or inside a text.
fn spelled_names(source: &str) -> Option<BTreeMap<String, usize>> {
    let mut spelled = BTreeMap::new();
    for token in lex(source, Mode::Module) {
        match token.ok()?.0 {
            Tok::Name { name } => *spelled.entry(name).or_default() += 1,
            Tok::String { value, .. } => {
                for word in value.split(|letter: char| !(letter.is_alphanumeric() || letter == '_'))
                {
                    if !word.is_empty() {
                        *spelled.entry(word.to_string()).or_default() += 1;
                    }
                }
            }
            _ => {}
        }
    }
    Some(spelled)
}

#[cfg(test)]
mod tests;
