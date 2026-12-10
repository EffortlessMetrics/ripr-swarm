//! Instance identity for simple tests of a private, per-instance container.
//! The caller has already established the reader is a pure projection.

use super::super::module_constants::mentions_identifier;
use super::super::related_tests::owner_class_locals;
use super::super::source_utils::test_body;
use super::super::{PythonOwner, PythonTest};
use rustpython_parser::ast::{Expr, Stmt};
use std::collections::{BTreeMap, BTreeSet};

/// Every read must be on a fresh instance that received no changed-method call.
/// Unknown statements, escapes and rebindings leave the ordinary reader in place.
pub(super) fn only_on_other_instances(
    test: &PythonTest,
    owner: &PythonOwner,
    reader: &str,
    owner_source: &str,
) -> bool {
    let class = &owner.class_path;
    let facts = &owner.class_facts;
    let rebinding = &test.constant_rebinding;
    if class.is_empty()
        || class.contains('.')
        || !facts.plain
        || !facts.no_bases
        || !facts.methods.contains(&owner.name)
        || !facts.methods.iter().any(|method| method == reader)
    {
        return false;
    }
    // An allocation or attribute hook can share instances, or choose the
    // observed container independently of the receiver.
    for hook in [
        "__new__",
        "__getattribute__",
        "__getattr__",
        "__setattr__",
        "__delattr__",
    ] {
        if mentions_identifier(owner_source, hook) {
            return false;
        }
    }
    if rebinding.implicit_reach
        || rebinding.header_reach
        || rebinding.fixture_substitution
        || rebinding.assigns_dunder_attribute()
        || rebinding.assigns_attribute(class)
        || rebinding.assigns_attribute(&owner.name)
        || rebinding.assigns_attribute(reader)
        || !test.decorators.is_empty()
    {
        return false;
    }
    // A second spelling could rebind or export the class. Only its declaration
    // is needed for this subset.
    if owner_source
        .lines()
        .filter(|line| mentions_identifier(line, class))
        .take(2)
        .count()
        != 1
    {
        return false;
    }
    let mut constructors = owner_class_locals(test, owner, class);
    constructors.retain(|path| {
        let binding = path.split('.').next().unwrap_or(path);
        !rebinding.rebinds(binding) && !rebinding.assigns_attribute(binding)
    });
    if constructors.is_empty() {
        return false;
    }
    test_body(test)
        .is_some_and(|statements| distinct_calls(&statements, &constructors, &owner.name, reader))
}

fn distinct_calls(
    statements: &[Stmt],
    constructors: &[String],
    method: &str,
    reader: &str,
) -> bool {
    let mut locals = BTreeMap::new();
    let mut changed = BTreeSet::new();
    let mut observed = BTreeSet::new();
    for (index, statement) in statements.iter().enumerate() {
        let expr = match statement {
            Stmt::Assign(assign) => {
                let [Expr::Name(target)] = assign.targets.as_slice() else {
                    return false;
                };
                let instance = match assign.value.as_ref() {
                    Expr::Call(call)
                        if call.keywords.is_empty()
                            && call.args.iter().all(literal)
                            && constructors
                                .iter()
                                .any(|class| names_callee(&call.func, class)) =>
                    {
                        index
                    }
                    Expr::Name(alias) => {
                        let Some(instance) = locals.get(alias.id.as_str()) else {
                            return false;
                        };
                        *instance
                    }
                    _ => return false,
                };
                if locals.insert(target.id.as_str(), instance).is_some() {
                    return false;
                }
                continue;
            }
            Stmt::Assert(assertion) if assertion.msg.is_none() => assertion.test.as_ref(),
            Stmt::Expr(statement) => statement.value.as_ref(),
            _ => return false,
        };
        let call = match expr {
            Expr::Call(call) => call,
            Expr::Compare(compare) => {
                let [right] = compare.comparators.as_slice() else {
                    return false;
                };
                match (compare.left.as_ref(), right) {
                    (Expr::Call(call), other) | (other, Expr::Call(call)) if literal(other) => call,
                    _ => return false,
                }
            }
            _ => return false,
        };
        let Expr::Attribute(attribute) = call.func.as_ref() else {
            return false;
        };
        let Expr::Name(receiver) = attribute.value.as_ref() else {
            return false;
        };
        let Some(&instance) = locals.get(receiver.id.as_str()) else {
            return false;
        };
        if !call.keywords.is_empty() || !call.args.iter().all(literal) {
            return false;
        }
        if attribute.attr.as_str() == method {
            changed.insert(instance);
        } else if attribute.attr.as_str() == reader && call.args.is_empty() {
            observed.insert(instance);
        } else {
            return false;
        }
    }
    !changed.is_empty() && !observed.is_empty() && changed.is_disjoint(&observed)
}

fn names_callee(expr: &Expr, path: &str) -> bool {
    match (expr, path.rsplit_once('.')) {
        (Expr::Name(name), None) => name.id.as_str() == path,
        (Expr::Attribute(attr), Some((parent, name))) => {
            attr.attr.as_str() == name && names_callee(&attr.value, parent)
        }
        _ => false,
    }
}

fn literal(expr: &Expr) -> bool {
    match expr {
        Expr::Constant(_) => true,
        Expr::List(list) => list.elts.iter().all(literal),
        Expr::Tuple(tuple) => tuple.elts.iter().all(literal),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
