//! #19680: literal arrays, `[...xs]` copies and their `sort` / `toSorted`
//! calls, and the probe inputs that tell two array expressions apart.
//!
//! `[...xs].sort((a, b) => a - b)` edited to `[...xs]` returns the same
//! array for an input that is already sorted, so an exact assertion on that
//! input passes on both versions. The evaluator folds an array literal whose
//! elements it can evaluate (a spread of an array it already holds included,
//! no holes), and `sort()` / `toSorted()` with no argument or with one
//! concise two-parameter arrow comparator, not optional-chained.
//!
//! The default sort compares the elements' plain-ASCII string forms, which
//! is the JavaScript order there (one byte per UTF-16 unit). A comparator is
//! evaluated on every pair first and must answer a number for each, with
//! opposite signs for swapped pairs; the stable sort it gives must then be
//! ordered by it. Anything else (another method, a nested array, a
//! non-integer number in the default order, a comparator that is not
//! consistent) is unsupported and keeps the verdict.
//!
//! Arrays are read only where the caller opts in (rule 18's withdrawal); the
//! readers that grant credit refuse an array input.

use super::{Env, Val, evaluate, string_methods::is_plain_ascii, to_text};
use oxc_ast::ast::{
    Argument, ArrayExpression, ArrayExpressionElement, BindingPattern, CallExpression, Expression,
    Statement,
};
use std::cmp::Ordering;

/// The most elements an evaluated array may hold. The pairwise comparator
/// check is quadratic, so this stays small.
const MAX_ELEMENTS: usize = 16;

pub(super) fn array_literal(array: &ArrayExpression<'_>, env: &Env, depth: usize) -> Option<Val> {
    let mut elements = Vec::new();
    for element in &array.elements {
        match element {
            ArrayExpressionElement::SpreadElement(spread) => {
                let Val::Arr(items) = evaluate(&spread.argument, env, depth)? else {
                    return None;
                };
                elements.extend(items);
            }
            ArrayExpressionElement::Elision(_) => return None,
            other => match evaluate(other.as_expression()?, env, depth)? {
                Val::Arr(_) => return None,
                value => elements.push(value),
            },
        }
        if elements.len() > MAX_ELEMENTS {
            return None;
        }
    }
    Some(Val::Arr(elements))
}

pub(super) fn array_method_call(call: &CallExpression<'_>, env: &Env, depth: usize) -> Option<Val> {
    if call.optional {
        return None;
    }
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    if member.optional || !matches!(member.property.name.as_str(), "sort" | "toSorted") {
        return None;
    }
    let Val::Arr(items) = evaluate(&member.object, env, depth)? else {
        return None;
    };
    match call.arguments.as_slice() {
        [] => default_sort(items),
        [Argument::ArrowFunctionExpression(arrow)] => {
            if arrow.r#async || !arrow.expression || arrow.params.rest.is_some() {
                return None;
            }
            let [left, right] = arrow.params.items.as_slice() else {
                return None;
            };
            let name = |parameter: &oxc_ast::ast::FormalParameter<'_>| match &parameter.pattern {
                BindingPattern::BindingIdentifier(id) if parameter.initializer.is_none() => {
                    Some(id.name.to_string())
                }
                _ => None,
            };
            let (left, right) = (name(left)?, name(right)?);
            if left == right {
                return None;
            }
            let [Statement::ExpressionStatement(body)] = arrow.body.statements.as_slice() else {
                return None;
            };
            comparator_sort(items, |a, b| {
                let mut scope: Env = vec![(left.clone(), a.clone()), (right.clone(), b.clone())];
                scope.extend(env.iter().cloned());
                match evaluate(&body.expression, &scope, depth)? {
                    Val::Num(n) if !n.is_nan() => Some(n.partial_cmp(&0.0)?),
                    _ => None,
                }
            })
        }
        _ => None,
    }
}

/// `Array.prototype.sort` with no comparator: elements ordered by their
/// string forms. Every element must print as plain ASCII text.
fn default_sort(items: Vec<Val>) -> Option<Val> {
    let mut keyed = Vec::with_capacity(items.len());
    for item in items {
        let key = to_text(&item)?;
        if !is_plain_ascii(&key) {
            return None;
        }
        keyed.push((key, item));
    }
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    Some(Val::Arr(keyed.into_iter().map(|(_, item)| item).collect()))
}

/// A stable sort by `compare`, read only when `compare` answers every pair
/// with opposite signs for swapped pairs and the sorted result is ordered by
/// it, so the JavaScript engine's sort gives the same array.
fn comparator_sort(
    items: Vec<Val>,
    compare: impl Fn(&Val, &Val) -> Option<Ordering>,
) -> Option<Val> {
    let count = items.len();
    let mut order = vec![vec![Ordering::Equal; count]; count];
    for (i, a) in items.iter().enumerate() {
        for (j, b) in items.iter().enumerate() {
            order[i][j] = compare(a, b)?;
        }
    }
    for i in 0..count {
        for j in 0..count {
            if order[i][j] != order[j][i].reverse() {
                return None;
            }
        }
    }
    let mut indices: Vec<usize> = (0..count).collect();
    indices.sort_by(|&i, &j| order[i][j]);
    for (position, &i) in indices.iter().enumerate() {
        if indices[position + 1..]
            .iter()
            .any(|&j| order[i][j] == Ordering::Greater)
        {
            return None;
        }
    }
    Some(Val::Arr(
        indices.into_iter().map(|i| items[i].clone()).collect(),
    ))
}

/// The probe inputs tried in place of an asserted array: the array itself,
/// reversed, and with an element below every other appended (a number one
/// less than the least number, or `""` among strings), so an already
/// sorted input becomes unsorted in either direction.
pub(super) fn probe_axis(items: &[Val]) -> Vec<Val> {
    let mut axis = vec![Val::Arr(items.to_vec())];
    let mut push = |candidate: Vec<Val>| {
        let candidate = Val::Arr(candidate);
        if !axis.contains(&candidate) {
            axis.push(candidate);
        }
    };
    push(items.iter().rev().cloned().collect());
    let least = if items.iter().all(|item| matches!(item, Val::Num(_))) {
        items
            .iter()
            .filter_map(|item| match item {
                Val::Num(n) => Some(*n),
                _ => None,
            })
            .reduce(f64::min)
            .map(|n| Val::Num(n - 1.0))
    } else if items.iter().all(|item| matches!(item, Val::Str(_))) {
        Some(Val::Str(String::new()))
    } else {
        None
    };
    if let Some(least) = least
        && items.len() < MAX_ELEMENTS
    {
        let mut appended = items.to_vec();
        appended.push(least);
        push(appended);
    }
    axis
}
