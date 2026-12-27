//! Which expressions are `unittest.mock.ANY` in one test file (#17967).
//!
//! `ANY` compares equal to everything, so an expected side made only of it
//! pins no value. The reading follows the binding, not the spelling: a name
//! `ANY` can be an enum member or a project constant, and those pin a value.
//! A hand-written matcher class defined in the same file whose `__eq__` is
//! shown permissive (it returns `True`, or only an `isinstance` check on the
//! compared value) pins no exact value either, for the same reason.

use super::super::exception_variant::identifier_count;
use super::super::expr_full_name;
use super::super::module_constants::{
    ModuleBindingFacts, nested_scope_may_bind, visit_exprs_in_statements,
};
use super::super::source_facts::parse_module_result;
use super::super::source_utils::WildcardBindings;
use rustpython_parser::ast::{Constant, Expr, Mod, Stmt};
use std::path::Path;

/// Whether `expr` has the shape a wildcard-only side can have: a name, an
/// `.ANY` attribute, a call of a bare class name, or a non-empty list, tuple
/// or dict display of those.
/// Purely syntactic; [`is_wildcard_only`] decides.
pub(super) fn could_be_wildcard_only(expr: &Expr) -> bool {
    match expr {
        Expr::Name(_) => true,
        Expr::Attribute(attribute) => attribute.attr.as_str() == "ANY",
        Expr::Call(call) => matches!(call.func.as_ref(), Expr::Name(_)),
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

/// Whether `expr` is `unittest.mock.ANY` under this file's bindings, a
/// shown permissive matcher instance under this file's bindings, or a
/// non-empty list, tuple or dict display whose every element or value is.
/// Such a side fixes a shape and dict keys but no value. A display that mixes
/// `ANY` with pinned values keeps the exact reading.
pub(super) fn is_wildcard_only(expr: &Expr, bindings: &WildcardBindings) -> bool {
    let all = |items: &[Expr]| {
        !items.is_empty() && items.iter().all(|item| is_wildcard_only(item, bindings))
    };
    match expr {
        Expr::Name(name) => {
            bindings.names.iter().any(|bound| bound == name.id.as_str())
                || bindings
                    .matcher_names
                    .iter()
                    .any(|bound| bound == name.id.as_str())
        }
        Expr::Attribute(attribute) => {
            attribute.attr.as_str() == "ANY"
                && expr_full_name(attribute.value.as_ref())
                    .is_some_and(|receiver| bindings.receivers.contains(&receiver))
        }
        Expr::Call(call) => match call.func.as_ref() {
            Expr::Name(name) => bindings
                .matcher_classes
                .iter()
                .any(|bound| bound == name.id.as_str()),
            _ => false,
        },
        Expr::List(list) => all(&list.elts),
        Expr::Tuple(tuple) => all(&tuple.elts),
        Expr::Dict(dict) => dict.keys.iter().all(Option::is_some) && all(&dict.values),
        _ => false,
    }
}

/// Whether a class body proves its `__eq__` permissive: exactly one `__eq__`
/// whose whole body is `return True` or `return isinstance(other, ...)`,
/// where `other` is the compared-value parameter. A value-comparing,
/// multi-statement, missing or repeated `__eq__` proves nothing.
fn has_permissive_eq(body: &[Stmt]) -> bool {
    let mut eqs = body.iter().filter_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == "__eq__" => Some(function),
        _ => None,
    });
    let Some(function) = eqs.next() else {
        return false;
    };
    if eqs.next().is_some() || function.body.len() != 1 {
        return false;
    }
    let Some(other) = function
        .args
        .posonlyargs
        .iter()
        .chain(function.args.args.iter())
        .nth(1)
        .map(|arg| arg.def.arg.as_str())
    else {
        return false;
    };
    let Stmt::Return(ret) = &function.body[0] else {
        return false;
    };
    let Some(value) = ret.value.as_ref() else {
        return false;
    };
    match value.as_ref() {
        Expr::Constant(constant) => matches!(constant.value, Constant::Bool(true)),
        Expr::Call(call) => {
            matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "isinstance")
                && call.args.len() >= 2
                && matches!(call.args.first(), Some(Expr::Name(name)) if name.id.as_str() == other)
        }
        _ => false,
    }
}

/// The names and receivers `text` binds to `unittest.mock.ANY` and to the
/// mock module.
///
/// Only a module-level `import` or `from ... import` of `unittest.mock`
/// counts, plus a module-level assignment aliasing one of those bindings or
/// a wildcard-only display of them that nothing can change. A top-level `mock` is not read: it may be the backport or a
/// project module of that name (`tests/mock.py` on pytest's rootdir path),
/// and this scan cannot tell them apart, so it keeps the exact reading.
/// The bound name counts only while it is bound once
/// in the module, nothing can rebind it, and no function or class body binds
/// the same name. Anything else (an import inside `try` or a function, a
/// second binding, a parameter of that name, an assignment to an `ANY`
/// attribute) yields no binding, which keeps the exact reading.
///
/// It also names module-level classes whose `__eq__` is shown permissive
/// (see [`has_permissive_eq`]) and module names bound once to an instance of
/// one. An imported, nested, rebound or value-comparing matcher class, and a
/// matcher name that any nested scope may rebind, yield no binding.
pub(super) fn scan(text: &str) -> WildcardBindings {
    let mut bindings = WildcardBindings::default();
    if !(text.contains("ANY") && text.contains("mock")) && !text.contains("__eq__") {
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
            Stmt::ClassDef(class) if has_permissive_eq(&class.body) => {
                bindings.matcher_classes.push(class.name.to_string());
            }
            _ => {}
        }
    }
    let stable = |spelled: &String| {
        let root = spelled.split('.').next().unwrap_or_default();
        facts.bound_once(root) && !nested_scope_may_bind(&module.body, root)
    };
    bindings.names.retain(stable);
    bindings.receivers.retain(stable);
    bindings.matcher_classes.retain(stable);
    if !bindings.matcher_classes.is_empty() {
        for stmt in &module.body {
            let bound_call: Option<(&str, &Expr)> = match stmt {
                Stmt::Assign(assign) if assign.targets.len() == 1 => match &assign.targets[0] {
                    Expr::Name(target) => Some((target.id.as_str(), assign.value.as_ref())),
                    _ => None,
                },
                Stmt::AnnAssign(assign) => match (assign.target.as_ref(), &assign.value) {
                    (Expr::Name(target), Some(value)) => Some((target.id.as_str(), value.as_ref())),
                    _ => None,
                },
                _ => None,
            };
            let Some((target, Expr::Call(call))) = bound_call else {
                continue;
            };
            if matches!(call.func.as_ref(), Expr::Name(name) if bindings.matcher_classes.iter().any(|bound| bound == name.id.as_str()))
            {
                bindings.matcher_names.push(target.to_string());
            }
        }
        bindings.matcher_names.retain(stable);
    }
    // `mock.ANY = 6` replaces the wildcard for every reader of the module.
    if facts.may_assign_attribute("ANY") {
        bindings.receivers.clear();
    }
    // An assignment alias of a wildcard-only expression (`anything =
    // mock.ANY`) binds the same wildcard under another name (#17967). Only a
    // module-level single-name assignment counts. The imports above are
    // already filtered and each alias is checked before the next one reads it,
    // so an alias of a rebound name is no wildcard.
    for stmt in &module.body {
        let Stmt::Assign(assign) = stmt else { continue };
        let [Expr::Name(target)] = assign.targets.as_slice() else {
            continue;
        };
        let name = target.id.to_string();
        if is_wildcard_only(&assign.value, &bindings)
            && stable(&name)
            && (!holds_mutable_display(&assign.value) || only_compared(text, &module.body, &name))
        {
            bindings.names.push(name);
        }
    }
    bindings
}

/// Whether a wildcard-only `expr` is, or holds, a list or dict display that
/// code can change in place.
fn holds_mutable_display(expr: &Expr) -> bool {
    match expr {
        Expr::List(_) | Expr::Dict(_) => true,
        Expr::Tuple(tuple) => tuple.elts.iter().any(holds_mutable_display),
        _ => false,
    }
}

/// Whether the file spells `name` only in its one binding and as a direct
/// operand of a comparison. Any other use (`name[0] = 8`, `name.update(..)`,
/// an argument, a second name for the same object) may change the display, so
/// a wildcard inside it may no longer be there.
fn only_compared(text: &str, statements: &[Stmt], name: &str) -> bool {
    let is_name = |expr: &Expr| matches!(expr, Expr::Name(read) if read.id.as_str() == name);
    let mut compared = 0;
    visit_exprs_in_statements(statements, &mut |expr| {
        if let Expr::Compare(compare) = expr {
            compared += usize::from(is_name(&compare.left))
                + compare
                    .comparators
                    .iter()
                    .filter(|side| is_name(side))
                    .count();
        }
    });
    identifier_count(text, name) == compared + 1
}
