//! A test may already catch a change in the type tags on a returned key (#17435).
//! This evidence only withholds a repair. Membership alone cannot prove that
//! the selected container distinguishes the two revisions.

use super::admission::{dotted_name, mentions_word};
use super::imported_call_operator::same_expression;
use super::related_tests::{PythonRelatedCandidate, owner_module_callees};
use super::source_utils::{normalized_path, test_body};
use super::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
use rustpython_parser::{Mode, parse};

pub(super) fn key_membership_test(
    old_line: Option<&str>,
    new_line: &str,
    owner: &PythonOwner,
    candidates: &[PythonRelatedCandidate<'_>],
) -> Option<String> {
    if owner.owner_kind != Some(OwnerKind::Function)
        || !["tuple", "map", "type"]
            .iter()
            .all(|token| new_line.contains(token))
    {
        return None;
    }
    let (old_prefix, old_args, old_tail) = type_tagged_return(old_line?)?;
    let (new_prefix, new_args, new_tail) = type_tagged_return(new_line)?;
    if !same_expression(&old_prefix, &new_prefix) || old_args != new_args || old_tail == new_tail {
        return None;
    }
    let starts_with_args = matches!(&new_prefix, Expr::Name(name) if name.id.as_str() == new_args);
    candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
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
                    let (member, collection, contained) = membership_operands(statement, test)?;
                    let Expr::Call(call) = member else {
                        return None;
                    };
                    let first = call.args.first()?;
                    if !callees.contains(&dotted_name(&call.func)?)
                        || !matches!(first, Expr::Constant(_))
                        || !independent_collection(
                            collection,
                            member,
                            contained,
                            starts_with_args.then_some(first),
                            &callees,
                            &statements[..=index],
                            test,
                        )
                    {
                        return None;
                    }
                    Some(format!("{} in {}", test.name, normalized_path(&test.file)))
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

fn membership_operands<'a>(
    statement: &'a Stmt,
    test: &PythonTest,
) -> Option<(&'a Expr, &'a Expr, bool)> {
    match statement {
        Stmt::Assert(check) => {
            let Expr::Compare(cmp) = check.test.as_ref() else {
                return None;
            };
            if !matches!(cmp.ops.as_slice(), [ast::CmpOp::In | ast::CmpOp::NotIn]) {
                return None;
            }
            Some((
                &cmp.left,
                cmp.comparators.first()?,
                matches!(cmp.ops[0], ast::CmpOp::In),
            ))
        }
        Stmt::Expr(statement) => {
            let Expr::Call(check) = statement.value.as_ref() else {
                return None;
            };
            let Expr::Attribute(method) = check.func.as_ref() else {
                return None;
            };
            if !matches!(method.value.as_ref(), Expr::Name(receiver) if receiver.id.as_str() == "self")
                || !test.has_standard_membership_assertion(method.attr.as_str())
            {
                return None;
            }
            let [member, collection, ..] = check.args.as_slice() else {
                return None;
            };
            Some((member, collection, method.attr.as_str() == "assertIn"))
        }
        _ => None,
    }
}

/// Recomputing the member on both sides makes membership insensitive to
/// changes in its value. Look through a local initialized in this test too.
fn independent_collection(
    collection: &Expr,
    member: &Expr,
    contained: bool,
    first_key_item: Option<&Expr>,
    callees: &[String],
    through_check: &[Stmt],
    test: &PythonTest,
) -> bool {
    let text = |range: TextRange| {
        test.body_text
            .get(usize::from(range.start())..usize::from(range.end()))
    };
    let value = if let Expr::Name(local) = collection {
        let Some((check, before)) = through_check.split_last() else {
            return false;
        };
        let Some((index, initializer)) = before.iter().enumerate().rev().find_map(
            |(index, statement)| {
                let Stmt::Assign(assign) = statement else {
                    return None;
                };
                matches!(assign.targets.as_slice(), [Expr::Name(target)] if target.id == local.id)
                    .then_some((index, assign.value.as_ref()))
            },
        ) else {
            return false;
        };
        // The initializer only says what the container holds at the
        // assertion if nothing in between can reach it: `cache.clear()`,
        // `del cache[k]`, an alias or a helper call may empty it, and an
        // empty container makes `not in` pass for both revisions. Any later
        // mention of the name, even in a string, withdraws the read. Another
        // membership check on the container only reads it.
        let reaches = |statement: &Stmt| {
            let Some(whole) = text(statement.range()) else {
                return true;
            };
            if !mentions_word(whole, local.id.as_str()) {
                return false;
            }
            // Outside the container operand itself, the check must not name it.
            let Some((_, Expr::Name(container), _)) = membership_operands(statement, test) else {
                return true;
            };
            container.id != local.id
                || [
                    TextRange::new(statement.range().start(), container.range.start()),
                    TextRange::new(container.range.end(), statement.range().end()),
                ]
                .into_iter()
                .any(|rest| text(rest).is_none_or(|rest| mentions_word(rest, local.id.as_str())))
        };
        // unittest evaluates the message before checking membership, so
        // even this assertion may have cleared the container.
        if reaches(check) {
            return false;
        }
        if let Expr::Call(factory) = initializer
            && let Expr::Attribute(attr) = factory.func.as_ref()
            && matches!(attr.value.as_ref(), Expr::Name(receiver) if receiver.id.as_str() == "self")
        {
            // cachetools populates the cache through a wrapper. Our evidence
            // comes from the adjacent checks on one local, independently of
            // how that local was populated before the pair.
            return before
                .last()
                .filter(|previous| !reaches(previous))
                .and_then(|previous| membership_operands(previous, test))
                .is_some_and(|(other_member, other_collection, prev_contained)| {
                    contained != prev_contained
                        && same_expression(collection, other_collection)
                        && contrasting_number_keys(member, other_member)
                });
        }
        if before[index + 1..].iter().any(reaches) {
            return false;
        }
        initializer
    } else {
        collection
    };
    // For `args + tags`, the first argument remains in both versions. A
    // different numeric value at that position rules out either key.
    let possible_prefix = |head: Option<&Expr>| {
        let Some((first, other)) = first_key_item.zip(head) else {
            return true;
        };
        let numbers = [first, other].into_iter().all(|item| {
            matches!(item, Expr::Constant(c) if matches!(c.value, ast::Constant::Int(_) | ast::Constant::Float(_)))
        });
        !numbers
            || text(first.range())
                .zip(text(other.range()))
                .is_none_or(|(a, b)| super::boundary::literals_equal(a, b) != Some(false))
    };
    // Scalar-only literals cannot contain a returned tuple. A literal
    // container must have an independently spelled possible key, and a copy
    // of the member itself defeats the comparison even when other keys exist.
    fn has_independent_key<'a>(
        entries: impl Iterator<Item = &'a Expr>,
        member: &Expr,
        callees: &[String],
        possible_prefix: impl Fn(Option<&Expr>) -> bool,
    ) -> bool {
        let mut possible = false;
        for entry in entries {
            if same_expression(entry, member) {
                return false;
            }
            match entry {
                Expr::Tuple(key) => possible |= possible_prefix(key.elts.first()),
                Expr::Call(key)
                    if dotted_name(&key.func).is_some_and(|name| callees.contains(&name)) =>
                {
                    // Another import spelling can call the same owner with
                    // the same arguments; its key follows the change too.
                    if let Expr::Call(subject) = member
                        && key.keywords.is_empty()
                        && subject.keywords.is_empty()
                        && key.args.len() == subject.args.len()
                        && key
                            .args
                            .iter()
                            .zip(&subject.args)
                            .all(|(a, b)| same_expression(a, b))
                    {
                        return false;
                    }
                    possible |= possible_prefix(key.args.first());
                }
                _ => {}
            }
        }
        possible
    }
    match value {
        Expr::Set(set) => has_independent_key(set.elts.iter(), member, callees, possible_prefix),
        Expr::List(list) => has_independent_key(list.elts.iter(), member, callees, possible_prefix),
        Expr::Tuple(tuple) => {
            has_independent_key(tuple.elts.iter(), member, callees, possible_prefix)
        }
        Expr::Dict(dict) => {
            has_independent_key(dict.keys.iter().flatten(), member, callees, possible_prefix)
        }
        _ => false,
    }
}

/// A single int and float can compare equal while their type tags differ.
/// Small integers convert exactly to f64.
fn contrasting_number_keys(left: &Expr, right: &Expr) -> bool {
    let (Expr::Call(left), Expr::Call(right)) = (left, right) else {
        return false;
    };
    let ([Expr::Constant(a)], [Expr::Constant(b)]) = (left.args.as_slice(), right.args.as_slice())
    else {
        return false;
    };
    if !left.keywords.is_empty()
        || !right.keywords.is_empty()
        || !same_expression(&left.func, &right.func)
    {
        return false;
    }
    let (integer, float) = match (&a.value, &b.value) {
        (ast::Constant::Int(i), ast::Constant::Float(f))
        | (ast::Constant::Float(f), ast::Constant::Int(i)) => (i, *f),
        _ => return false,
    };
    integer
        .to_string()
        .parse::<i32>()
        .is_ok_and(|i| f64::from(i).total_cmp(&float).is_eq())
}
