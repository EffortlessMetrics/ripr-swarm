//! Which expressions are `unittest.mock.ANY` in one test file (#17967).
//!
//! `ANY` compares equal to everything, so an expected side made only of it
//! pins no value. The reading follows the binding, not the spelling: a name
//! `ANY` can be an enum member or a project constant, and those pin a value.

use super::super::expr_full_name;
use super::super::module_constants::{ModuleBindingFacts, nested_scope_may_bind};
use super::super::source_facts::parse_module_result;
use super::super::source_utils::WildcardBindings;
use rustpython_parser::ast::{Expr, Mod, Stmt};
use std::path::Path;

/// Whether `expr` has the shape a wildcard-only side can have: a name, an
/// `.ANY` attribute, or a non-empty list, tuple or dict display of those.
/// Purely syntactic; [`is_wildcard_only`] decides.
pub(super) fn could_be_wildcard_only(expr: &Expr) -> bool {
    match expr {
        Expr::Name(_) => true,
        Expr::Attribute(attribute) => attribute.attr.as_str() == "ANY",
        Expr::List(list) => !list.elts.is_empty() && list.elts.iter().all(could_be_wildcard_only),
        Expr::Tuple(tuple) => {
            !tuple.elts.is_empty() && tuple.elts.iter().all(could_be_wildcard_only)
        }
        Expr::Dict(dict) => {
            !dict.values.is_empty()
                && dict.keys.iter().all(Option::is_some)
                && dict.values.iter().all(could_be_wildcard_only)
        }
        _ => false,
    }
}

/// Whether `expr` is `unittest.mock.ANY` under this file's bindings, or a
/// non-empty list, tuple or dict display whose every element or value is.
/// Such a side fixes a shape and dict keys but no value. A display that mixes
/// `ANY` with pinned values keeps the exact reading.
pub(super) fn is_wildcard_only(expr: &Expr, bindings: &WildcardBindings) -> bool {
    let all = |items: &[Expr]| {
        !items.is_empty() && items.iter().all(|item| is_wildcard_only(item, bindings))
    };
    match expr {
        Expr::Name(name) => bindings.names.iter().any(|bound| bound == name.id.as_str()),
        Expr::Attribute(attribute) => {
            attribute.attr.as_str() == "ANY"
                && expr_full_name(attribute.value.as_ref())
                    .is_some_and(|receiver| bindings.receivers.contains(&receiver))
        }
        Expr::List(list) => all(&list.elts),
        Expr::Tuple(tuple) => all(&tuple.elts),
        Expr::Dict(dict) => dict.keys.iter().all(Option::is_some) && all(&dict.values),
        _ => false,
    }
}

/// The names and receivers `text` binds to `unittest.mock.ANY` and to the
/// mock module.
///
/// Only a module-level `import` or `from ... import` of `unittest.mock`
/// counts, plus a module-level assignment aliasing one of those bindings or
/// a wildcard-only display of them. A top-level `mock` is not read: it may be the backport or a
/// project module of that name (`tests/mock.py` on pytest's rootdir path),
/// and this scan cannot tell them apart, so it keeps the exact reading.
/// The bound name counts only while it is bound once
/// in the module, nothing can rebind it, and no function or class body binds
/// the same name. Anything else (an import inside `try` or a function, a
/// second binding, a parameter of that name, an assignment to an `ANY`
/// attribute) yields no binding, which keeps the exact reading.
pub(super) fn scan(text: &str) -> WildcardBindings {
    let mut bindings = WildcardBindings::default();
    if !text.contains("ANY") || !text.contains("mock") {
        return bindings;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("wildcard-scan.py"), text) else {
        return bindings;
    };
    let facts = ModuleBindingFacts::of(text, &module.body);
    let is_mock_module = |name: &str| name == "unittest.mock";
    for stmt in &module.body {
        match stmt {
            Stmt::ImportFrom(import) if import.level.is_none_or(|level| level.to_u32() == 0) => {
                let from = import.module.as_ref().map_or("", |module| module.as_str());
                for alias in &import.names {
                    let bound = alias.asname.as_ref().unwrap_or(&alias.name).to_string();
                    if is_mock_module(from) && alias.name.as_str() == "ANY" {
                        bindings.names.push(bound);
                    } else if from == "unittest" && alias.name.as_str() == "mock" {
                        bindings.receivers.push(bound);
                    }
                }
            }
            Stmt::Import(import) => {
                for alias in &import.names {
                    if !is_mock_module(alias.name.as_str()) {
                        continue;
                    }
                    // `import unittest.mock` binds `unittest`; the receiver
                    // is still spelled `unittest.mock`.
                    bindings.receivers.push(
                        alias
                            .asname
                            .as_ref()
                            .map_or_else(|| alias.name.to_string(), ToString::to_string),
                    );
                }
            }
            _ => {}
        }
    }
    // An assignment alias of a wildcard-only expression (`anything =
    // mock.ANY`) binds the same wildcard under another name (#17967). Only a
    // module-level single-name assignment counts; the stability filter below
    // drops any name bound again or bound inside a function or class body.
    for stmt in &module.body {
        let Stmt::Assign(assign) = stmt else { continue };
        let [target] = assign.targets.as_slice() else {
            continue;
        };
        let rustpython_parser::ast::Expr::Name(name) = target else {
            continue;
        };
        if is_wildcard_only(&assign.value, &bindings) {
            bindings.names.push(name.id.to_string());
        }
    }
    let stable = |spelled: &String| {
        let root = spelled.split('.').next().unwrap_or_default();
        facts.bound_once(root) && !nested_scope_may_bind(&module.body, root)
    };
    bindings.names.retain(stable);
    bindings.receivers.retain(stable);
    // `mock.ANY = 6` replaces the wildcard for every reader of the module.
    if facts.may_assign_attribute("ANY") {
        bindings.receivers.clear();
    }
    bindings
}
