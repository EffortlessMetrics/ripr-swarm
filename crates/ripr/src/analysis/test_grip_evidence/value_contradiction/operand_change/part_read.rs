//! #21523: reads of one part of a returned list or text.
//!
//! `assert_eq!(list(5).get(0), Some(&7))` passes on both versions when they
//! return `[7]` and `[7, 1]`. The part is computed from the held value, so a
//! read past its end, which may panic, has no value here.

use super::{Operand, integer};
use ra_ap_syntax::ast::{self, HasArgList};
use std::cmp::Ordering;

/// A method that returns one part of the receiver, or a position in it.
/// `arguments` are the evaluated arguments of `call`.
pub(super) fn part_method(
    call: &ast::MethodCallExpr,
    name: &str,
    receiver: &Operand,
    arguments: &[Operand],
) -> Option<Operand> {
    let some = |value: Option<Operand>| Some(Operand::Maybe(value.map(Box::new)));
    let position = |at: Option<usize>| match at {
        Some(at) => some(Some(integer(i128::try_from(at).ok()?, Some("usize"))?)),
        None => some(None),
    };
    let texts = |parts: Vec<&str>| {
        Some(Operand::Vector(
            parts
                .into_iter()
                .map(|part| Operand::Text(part.to_owned()))
                .collect(),
        ))
    };
    match (name, receiver, arguments) {
        ("next", Operand::Vector(values), []) => some(values.first().cloned()),
        // `get(&key)` looks a key up; only a position is spelled bare.
        ("get" | "nth", Operand::Vector(values), [Operand::Int { value, .. }])
            if !takes_a_reference(call) =>
        {
            some(values.get(usize::try_from(*value).ok()?).cloned())
        }
        ("min" | "max", Operand::Vector(values), []) => some(extreme(name, values)?),
        ("bytes" | "as_bytes" | "into_bytes", Operand::Text(text), []) => text
            .bytes()
            .map(|byte| integer(i128::from(byte), Some("u8")))
            .collect::<Option<Vec<_>>>()
            .map(Operand::Vector),
        ("lines", Operand::Text(text), []) => texts(text.lines().collect()),
        ("split", Operand::Text(text), [Operand::Text(at)]) => {
            texts(text.split(at.as_str()).collect())
        }
        ("find", Operand::Text(text), [Operand::Text(part)]) => position(text.find(part.as_str())),
        ("rfind", Operand::Text(text), [Operand::Text(part)]) => {
            position(text.rfind(part.as_str()))
        }
        _ => None,
    }
}

/// The part of `of` between two positions, `None` when the range does not fit.
/// `end` is the position after the last one.
pub(super) fn slice(of: Operand, start: Option<usize>, end: Option<usize>) -> Option<Operand> {
    let start = start.unwrap_or(0);
    match of {
        Operand::Text(text) => Some(Operand::Text(
            text.get(start..end.unwrap_or(text.len()))?.to_owned(),
        )),
        Operand::Vector(values) | Operand::List(values) => Some(Operand::Vector(
            values.get(start..end.unwrap_or(values.len()))?.to_vec(),
        )),
        _ => None,
    }
}

fn takes_a_reference(call: &ast::MethodCallExpr) -> bool {
    call.arg_list()
        .is_none_or(|list| list.args().any(|at| matches!(at, ast::Expr::RefExpr(_))))
}

/// The smallest or largest of values of one kind. The outer `None` is a kind
/// whose order is not read.
fn extreme(name: &str, values: &[Operand]) -> Option<Option<Operand>> {
    let wanted = if name == "min" {
        Ordering::Less
    } else {
        Ordering::Greater
    };
    let mut best: Option<&Operand> = None;
    for value in values {
        if order(value, best.unwrap_or(value))? == wanted || best.is_none() {
            best = Some(value);
        }
    }
    Some(best.cloned())
}

pub(super) fn order(left: &Operand, right: &Operand) -> Option<Ordering> {
    match (left, right) {
        (Operand::Int { value: left, .. }, Operand::Int { value: right, .. }) => {
            Some(left.cmp(right))
        }
        (Operand::Text(left), Operand::Text(right)) => Some(left.cmp(right)),
        (Operand::Bool(left), Operand::Bool(right)) => Some(left.cmp(right)),
        (Operand::Maybe(Some(left)), Operand::Maybe(Some(right))) => order(left, right),
        // `None` comes before every `Some`.
        (Operand::Maybe(_) | Operand::Empty(_), Operand::Maybe(_) | Operand::Empty(_)) => {
            let is_some = |value: &Operand| matches!(value, Operand::Maybe(Some(_)));
            Some(is_some(left).cmp(&is_some(right)))
        }
        // The first part that differs decides, then the length.
        (Operand::List(left), Operand::List(right))
        | (Operand::Vector(left), Operand::Vector(right)) => {
            for (left, right) in left.iter().zip(right) {
                match order(left, right)? {
                    Ordering::Equal => {}
                    decided => return Some(decided),
                }
            }
            Some(left.len().cmp(&right.len()))
        }
        _ => None,
    }
}
