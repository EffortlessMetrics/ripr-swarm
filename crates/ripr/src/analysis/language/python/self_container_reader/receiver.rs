//! Instance identity for simple tests of a private, per-instance container.
//! The caller has already established the reader is a pure projection.

use super::super::module_constants::mentions_identifier;
use super::super::related_tests::{builtin_is_shadowed, owner_class_locals};
use super::super::source_utils::test_body;
use super::super::{PythonOwner, PythonTest};
use rustpython_parser::ast::{CmpOp, Constant, Expr, ExprCall, Stmt};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SliceLimit {
    SeparateInstance,
    /// Every content read of a changed instance precedes its changed call.
    ReadBeforeChange,
    NoElementComparison,
}

/// Resolve the constructors before interpreting what a simple, direct reader
/// call observes. Unknown statements or escaping instances retain the verdict.
pub(super) fn slice_limit(
    test: &PythonTest,
    owner: &PythonOwner,
    reader: &str,
    owner_source: &str,
) -> Option<SliceLimit> {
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
        return None;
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
            return None;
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
        return None;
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
        return None;
    }
    let mut constructors = owner_class_locals(test, owner, class);
    constructors.retain(|path| {
        let binding = path.split('.').next().unwrap_or(path);
        !rebinding.rebinds(binding) && !rebinding.assigns_attribute(binding)
    });
    if constructors.is_empty() {
        return None;
    }
    let len_is_builtin = !builtin_is_shadowed(test, "len") && !rebinding.assigns_attribute("len");
    observed_calls(
        &test_body(test)?,
        &constructors,
        &owner.name,
        reader,
        len_is_builtin,
    )
}

fn observed_calls(
    statements: &[Stmt],
    constructors: &[String],
    method: &str,
    reader: &str,
    len_is_builtin: bool,
) -> Option<SliceLimit> {
    let mut locals = BTreeMap::new();
    let mut changed = BTreeSet::new();
    // Content reads of an instance after its own changed call observe the
    // write; any other read (before that call, or of an instance never
    // changed) does not (#18609 review: statement order matters).
    let mut observing_reads = BTreeSet::new();
    let mut other_reads = BTreeSet::new();
    let mut reads_without_contents = false;
    for (index, statement) in statements.iter().enumerate() {
        let (expr, assertion) = match statement {
            Stmt::Assign(assign) => {
                let [Expr::Name(target)] = assign.targets.as_slice() else {
                    return None;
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
                    Expr::Name(alias) => *locals.get(alias.id.as_str())?,
                    _ => return None,
                };
                if locals.insert(target.id.as_str(), instance).is_some() {
                    return None;
                }
                continue;
            }
            Stmt::Assert(assertion) if assertion.msg.is_none() => (assertion.test.as_ref(), true),
            Stmt::Expr(statement) => (statement.value.as_ref(), false),
            _ => return None,
        };
        if assertion && let Some(call) = non_content_assertion(expr, reader, len_is_builtin) {
            let (receiver, _) = receiver_method(call)?;
            locals.get(receiver)?;
            reads_without_contents = true;
            continue;
        }
        let call = match expr {
            Expr::Call(call) => call,
            Expr::Compare(compare) => {
                let [right] = compare.comparators.as_slice() else {
                    return None;
                };
                match (compare.left.as_ref(), right) {
                    (Expr::Call(call), other) | (other, Expr::Call(call)) if literal(other) => call,
                    _ => return None,
                }
            }
            _ => return None,
        };
        let (receiver, name) = receiver_method(call)?;
        let &instance = locals.get(receiver)?;
        if !call.keywords.is_empty() || !call.args.iter().all(literal) {
            return None;
        }
        if name == method {
            changed.insert(instance);
        } else if name == reader && call.args.is_empty() {
            if changed.contains(&instance) {
                observing_reads.insert(instance);
            } else {
                other_reads.insert(instance);
            }
        } else {
            return None;
        }
    }
    if changed.is_empty() {
        return None;
    }
    if !observing_reads.is_empty() {
        None
    } else if !other_reads.is_empty() {
        if other_reads.is_subset(&changed) {
            Some(SliceLimit::ReadBeforeChange)
        } else {
            Some(SliceLimit::SeparateInstance)
        }
    } else if reads_without_contents {
        Some(SliceLimit::NoElementComparison)
    } else {
        None
    }
}

fn receiver_method(call: &ExprCall) -> Option<(&str, &str)> {
    let Expr::Attribute(attr) = call.func.as_ref() else {
        return None;
    };
    let Expr::Name(receiver) = attr.value.as_ref() else {
        return None;
    };
    Some((receiver.id.as_str(), attr.attr.as_str()))
}

/// These direct assertions can inspect the returned list without comparing
/// its elements to an independent expectation. A compound assertion can
/// contain another value read and must keep its original evidence.
fn non_content_assertion<'a>(
    expr: &'a Expr,
    reader: &str,
    len_is_builtin: bool,
) -> Option<&'a ExprCall> {
    let read = |expr: &'a Expr| match expr {
        Expr::Call(call)
            if call.args.is_empty()
                && call.keywords.is_empty()
                && receiver_method(call).is_some_and(|(_, name)| name == reader) =>
        {
            Some(call)
        }
        _ => None,
    };
    let Expr::Compare(compare) = expr else {
        return read(expr);
    };
    let [right] = compare.comparators.as_slice() else {
        return None;
    };
    let left = compare.left.as_ref();
    let [op] = compare.ops.as_slice() else {
        return None;
    };
    match op {
        CmpOp::Is | CmpOp::IsNot => match (left, right) {
            (Expr::Constant(c), other) | (other, Expr::Constant(c))
                if c.value == Constant::None =>
            {
                read(other)
            }
            _ => None,
        },
        CmpOp::Eq | CmpOp::NotEq => {
            if let (Some(a), Some(b)) = (read(left), read(right)) {
                return (receiver_method(a) == receiver_method(b)).then_some(a);
            }
            let (call, integer) = match (left, right) {
                (Expr::Call(call), Expr::Constant(c)) | (Expr::Constant(c), Expr::Call(call)) => {
                    (call, c)
                }
                _ => return None,
            };
            if !len_is_builtin
                || !matches!(integer.value, Constant::Int(_))
                || !matches!(call.func.as_ref(), Expr::Name(n) if n.id.as_str()=="len")
                || !call.keywords.is_empty()
            {
                return None;
            }
            let [argument] = call.args.as_slice() else {
                return None;
            };
            read(argument)
        }
        _ => None,
    }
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
