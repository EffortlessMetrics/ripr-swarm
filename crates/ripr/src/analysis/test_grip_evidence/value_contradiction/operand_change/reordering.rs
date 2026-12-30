//! #21680, #21686: writes that change a whole list or text in place: `sort()`,
//! `sort_by(|a, b| b.cmp(a))`, `dedup()`, `truncate(2)`, `extend(more)`.

use super::body_owner::{held_at, place_in};
use super::closures::Applied;
use super::part_read::order;
use super::std_values::as_ordering;
use super::{BTreeMap, Operand, Reading, Scope, Version};
use ra_ap_syntax::{
    AstNode, ast,
    ast::{HasArgList, HasGenericArgs},
};
use std::cmp::Ordering;

/// Run `call` when it is one of these writes. The outer `None` when it is not,
/// `Some(false)` when it is one that is not read.
pub(super) fn rewrite(
    reading: &Reading<'_>,
    version: Version,
    call: &ast::MethodCallExpr,
    method: &str,
    names: &mut BTreeMap<String, Operand>,
) -> Option<bool> {
    if !matches!(
        method,
        "sort"
            | "sort_unstable"
            | "sort_by"
            | "sort_unstable_by"
            | "sort_by_key"
            | "sort_unstable_by_key"
            | "sort_by_cached_key"
            | "reverse"
            | "dedup"
            | "pop"
            | "truncate"
            | "swap"
            | "remove"
            | "extend"
            | "extend_from_slice"
            | "append"
            | "retain"
    ) {
        return None;
    }
    let place = call.receiver()?;
    // `order.reverse()` gives a value.
    let held = held_at(&place, names)?.clone();
    if !matches!(held, Operand::Vector(_) | Operand::Text(_)) || call.generic_arg_list().is_some() {
        return None;
    }
    let after = rewritten(reading, version, call, method, held, names);
    Some(match (after, place_in(&place, names)) {
        (Some(after), Some(held)) => {
            *held = after;
            true
        }
        _ => false,
    })
}

/// Run `std::mem::swap(&mut a, &mut b)`. The outer `None` when `call` is not
/// that, `Some(false)` when its places are not read.
pub(super) fn exchange(
    call: &ast::CallExpr,
    names: &mut BTreeMap<String, Operand>,
) -> Option<bool> {
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let path = callee.syntax().text().to_string();
    if !matches!(
        path.as_str(),
        "std::mem::swap" | "core::mem::swap" | "mem::swap"
    ) {
        return None;
    }
    let mut places = call.arg_list()?.args().map(|argument| match argument {
        ast::Expr::RefExpr(lent) if lent.mut_token().is_some() => lent.expr(),
        // `a` and `b` that are `&mut` themselves.
        ast::Expr::PathExpr(_) => Some(argument),
        _ => None,
    });
    let (Some(Some(left)), Some(Some(right)), None) = (places.next(), places.next(), places.next())
    else {
        return Some(false);
    };
    let (Some(first), Some(second)) = (
        held_at(&left, names).cloned(),
        held_at(&right, names).cloned(),
    ) else {
        return Some(false);
    };
    for (place, value) in [(left, second), (right, first)] {
        match place_in(&place, names) {
            Some(held) => *held = value,
            None => return Some(false),
        }
    }
    Some(true)
}

fn rewritten(
    reading: &Reading<'_>,
    version: Version,
    call: &ast::MethodCallExpr,
    method: &str,
    held: Operand,
    names: &BTreeMap<String, Operand>,
) -> Option<Operand> {
    let mut arguments = call.arg_list()?.args();
    let first = arguments.next();
    let second = arguments.next();
    let eval = |expr: Option<ast::Expr>| reading.eval(&expr?, version, Scope::Owner(names), 0);
    let position = |expr: Option<ast::Expr>| match eval(expr)? {
        Operand::Int { value, .. } => usize::try_from(value).ok(),
        _ => None,
    };
    let run =
        |given: &[Operand]| Applied::read(first.as_ref()?)?.at(reading, version, names, 0, given);
    let values = match held {
        Operand::Vector(values) => values,
        Operand::Text(mut text) => {
            match method {
                "pop" if first.is_none() => {
                    text.pop();
                }
                "truncate" => {
                    let length = position(first.clone())?;
                    if length < text.len() {
                        text = text.get(..length)?.to_owned();
                    }
                }
                _ => return None,
            }
            return Some(Operand::Text(text));
        }
        _ => return None,
    };
    let mut values = values;
    match method {
        "sort" | "sort_unstable" if first.is_none() => return sorted(values, &order),
        "sort_by" | "sort_unstable_by" => {
            return sorted(values, &|left, right| {
                settled(
                    method,
                    as_ordering(&run(&[left.clone(), right.clone()])?)?,
                    left,
                    right,
                )
            });
        }
        "sort_by_key" | "sort_unstable_by_key" | "sort_by_cached_key" => {
            return sorted(values, &|left, right| {
                let order = order(
                    &run(std::slice::from_ref(left))?,
                    &run(std::slice::from_ref(right))?,
                )?;
                settled(method, order, left, right)
            });
        }
        "reverse" if first.is_none() => values.reverse(),
        "dedup" if first.is_none() => values.dedup_by(|left, right| left.same(right)),
        "pop" if first.is_none() => {
            values.pop();
        }
        "truncate" => values.truncate(position(first)?),
        "swap" => {
            let (left, right) = (position(first)?, position(second)?);
            // Past the end it panics.
            if left.max(right) >= values.len() {
                return None;
            }
            values.swap(left, right);
        }
        "remove" => {
            let at = position(first)?;
            if at >= values.len() {
                return None;
            }
            values.remove(at);
        }
        "extend" | "extend_from_slice" => match eval(first)? {
            Operand::Vector(more) | Operand::List(more) => values.extend(more),
            _ => return None,
        },
        "retain" => {
            let mut kept = Vec::new();
            for value in values {
                match run(std::slice::from_ref(&value))? {
                    Operand::Bool(true) => kept.push(value),
                    Operand::Bool(false) => {}
                    _ => return None,
                }
            }
            return Some(Operand::Vector(kept));
        }
        // `append` empties the list it takes from.
        _ => return None,
    }
    Some(Operand::Vector(values))
}

/// `order`, unless an unstable sort may put the two either way.
fn settled(method: &str, order: Ordering, left: &Operand, right: &Operand) -> Option<Ordering> {
    let is_open = method.contains("unstable") && order == Ordering::Equal && !left.same(right);
    (!is_open).then_some(order)
}

/// `values` in `order`, equal ones as they stood.
fn sorted(
    values: Vec<Operand>,
    order: &dyn Fn(&Operand, &Operand) -> Option<Ordering>,
) -> Option<Operand> {
    let mut sorted: Vec<Operand> = Vec::with_capacity(values.len());
    for value in values {
        let mut at = sorted.len();
        while let Some(before) = at.checked_sub(1)
            && order(sorted.get(before)?, &value)? == Ordering::Greater
        {
            at = before;
        }
        sorted.insert(at, value);
    }
    Some(Operand::Vector(sorted))
}
