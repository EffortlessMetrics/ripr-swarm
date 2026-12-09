//! A test may already catch a change in the type tags on a returned key (#17435).
//! This evidence only withholds a repair. Membership alone cannot prove that
//! the selected container distinguishes the two revisions.

use super::PythonOwner;
use super::admission::dotted_name;
use super::imported_call_operator::same_expression;
use super::related_tests::{PythonRelatedCandidate, owner_module_callees};
use super::source_utils::{normalized_path, test_body, text_for_range};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use rustpython_parser::{Mode, parse};

pub(super) fn key_membership_assertion(
    old_line: Option<&str>,
    new_line: &str,
    owner: &PythonOwner,
    candidates: &[PythonRelatedCandidate<'_>],
) -> Option<(String, String)> {
    if owner.owner_kind != Some(OwnerKind::Function) || !new_line.contains("type") {
        return None;
    }
    let (old_prefix, old_args, old_tail) = type_tagged_return(old_line?)?;
    let (new_prefix, new_args, new_tail) = type_tagged_return(new_line)?;
    if !same_expression(&old_prefix, &new_prefix) || old_args != new_args || old_tail == new_tail {
        return None;
    }
    candidates
        .iter()
        .filter(|c| c.relation.uses_oracle())
        .find_map(|candidate| {
            let test = candidate.test;
            let callees = owner_module_callees(test, owner);
            if callees.is_empty() || test.constant_rebinding.assigns_attribute(&owner.name) {
                return None;
            }
            let statements = test_body(test)?;
            statements
                .iter()
                .enumerate()
                .find_map(|(index, statement)| {
                    let (member, collection) = membership_operands(statement)?;
                    let Expr::Call(call) = member else {
                        return None;
                    };
                    if !callees.contains(&dotted_name(&call.func)?)
                        || !matches!(call.args.first(), Some(Expr::Constant(_)))
                        || !independent_collection(
                            collection,
                            member,
                            &callees,
                            &statements[..index],
                        )
                    {
                        return None;
                    }
                    Some((
                        format!("{} in {}", test.name, normalized_path(&test.file)),
                        text_for_range(&test.body_text, statement.range()),
                    ))
                })
        })
}

/// `prefix + tuple(map(type, args))` and its `args[1:]` counterpart select
/// different type tags for a nonempty positional call. Preserve the base key
/// and the argument source on both sides of this bounded read.
fn type_tagged_return(line: &str) -> Option<(Expr, String, bool)> {
    let Mod::Module(module) = parse(line.trim(), Mode::Module, "<return>").ok()? else {
        return None;
    };
    let [Stmt::Return(ret)] = module.body.as_slice() else {
        return None;
    };
    let Expr::BinOp(sum) = ret.value.as_deref()? else {
        return None;
    };
    if sum.op != ast::Operator::Add {
        return None;
    }
    let Expr::Call(tuple) = sum.right.as_ref() else {
        return None;
    };
    let [Expr::Call(map)] = tuple.args.as_slice() else {
        return None;
    };
    let [Expr::Name(kind), sequence] = map.args.as_slice() else {
        return None;
    };
    if !matches!(tuple.func.as_ref(), Expr::Name(name) if name.id.as_str() == "tuple")
        || !matches!(map.func.as_ref(), Expr::Name(name) if name.id.as_str() == "map")
        || kind.id.as_str() != "type"
        || !tuple.keywords.is_empty()
        || !map.keywords.is_empty()
    {
        return None;
    }
    let (args, tail) = match sequence {
        Expr::Name(name) => (&name.id, false),
        Expr::Subscript(sub) => {
            let Expr::Name(name) = sub.value.as_ref() else {
                return None;
            };
            let Expr::Slice(slice) = sub.slice.as_ref() else {
                return None;
            };
            if !matches!(slice.lower.as_deref(), Some(Expr::Constant(value)) if matches!(&value.value, ast::Constant::Int(i) if i.to_string() == "1"))
                || slice.upper.is_some()
                || slice.step.is_some()
            {
                return None;
            }
            (&name.id, true)
        }
        _ => return None,
    };
    Some((sum.left.as_ref().clone(), args.to_string(), tail))
}

fn membership_operands(statement: &Stmt) -> Option<(&Expr, &Expr)> {
    match statement {
        Stmt::Assert(check) => {
            let Expr::Compare(cmp) = check.test.as_ref() else {
                return None;
            };
            if !matches!(cmp.ops.as_slice(), [ast::CmpOp::In | ast::CmpOp::NotIn]) {
                return None;
            }
            Some((&cmp.left, cmp.comparators.first()?))
        }
        Stmt::Expr(statement) => {
            let Expr::Call(check) = statement.value.as_ref() else {
                return None;
            };
            let Expr::Attribute(method) = check.func.as_ref() else {
                return None;
            };
            if !matches!(method.value.as_ref(), Expr::Name(receiver) if receiver.id.as_str() == "self")
                || !matches!(method.attr.as_str(), "assertIn" | "assertNotIn")
            {
                return None;
            }
            let [member, collection, ..] = check.args.as_slice() else {
                return None;
            };
            Some((member, collection))
        }
        _ => None,
    }
}

/// Recomputing the member on both sides makes membership insensitive to
/// changes in its value. Look through a local initialized in this test too.
fn independent_collection(
    collection: &Expr,
    member: &Expr,
    callees: &[String],
    before: &[Stmt],
) -> bool {
    let value = if let Expr::Name(local) = collection {
        let Some(initializer) = before.iter().rev().find_map(|statement| {
            let Stmt::Assign(assign) = statement else {
                return None;
            };
            matches!(assign.targets.as_slice(), [Expr::Name(target)] if target.id == local.id)
                .then_some(assign.value.as_ref())
        }) else {
            return false;
        };
        initializer
    } else {
        collection
    };
    // Scalar-only literals cannot contain a returned tuple. A literal
    // container must have an independently spelled possible key, and a copy
    // of the member itself defeats the comparison even when other keys exist.
    fn has_independent_key<'a>(
        entries: impl Iterator<Item = &'a Expr>,
        member: &Expr,
        callees: &[String],
    ) -> bool {
        let mut possible = false;
        for entry in entries {
            if same_expression(entry, member) {
                return false;
            }
            possible |= matches!(entry, Expr::Tuple(_))
                || matches!(entry, Expr::Call(call) if dotted_name(&call.func).is_some_and(|name| callees.contains(&name)));
        }
        possible
    }
    match value {
        Expr::Set(set) => has_independent_key(set.elts.iter(), member, callees),
        Expr::List(list) => has_independent_key(list.elts.iter(), member, callees),
        Expr::Tuple(tuple) => has_independent_key(tuple.elts.iter(), member, callees),
        Expr::Dict(dict) => has_independent_key(dict.keys.iter().flatten(), member, callees),
        // A project cache may be constructed here and populated by the code
        // under test before the membership assertion (tkem/cachetools).
        Expr::Call(call) => {
            matches!(collection, Expr::Name(_))
                && !call.args.is_empty()
                && call.args.iter().all(|arg| matches!(arg, Expr::Constant(_)))
                && call.keywords.is_empty()
        }
        _ => false,
    }
}
