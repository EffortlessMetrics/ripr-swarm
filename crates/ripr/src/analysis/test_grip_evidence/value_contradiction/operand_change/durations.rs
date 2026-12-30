//! #21662: `std::time::Duration`, held as its nanoseconds.

use super::{BTreeMap, Operand, integer};
use ra_ap_syntax::ast::{ArithOp, BinaryOp, CmpOp};

const NAME: &str = "Duration";
const FIELD: &str = "nanoseconds";
const SECOND: i128 = 1_000_000_000;

fn held(nanoseconds: i128) -> Option<Operand> {
    // The most a duration holds; a negative one panics.
    if !(0..=i128::from(u64::MAX) * SECOND).contains(&nanoseconds) {
        return None;
    }
    let value = Operand::Int {
        value: nanoseconds,
        ty: None,
    };
    Some(Operand::Record(
        NAME.to_owned(),
        BTreeMap::from([(FIELD.to_owned(), value)]),
    ))
}

fn nanoseconds(value: &Operand) -> Option<i128> {
    let Operand::Record(name, fields) = value else {
        return None;
    };
    match (name.as_str(), fields.get(FIELD)) {
        (NAME, Some(Operand::Int { value, .. })) => Some(*value),
        _ => None,
    }
}

/// Whether `value` is a duration.
pub(super) fn is_one(value: &Operand) -> bool {
    nanoseconds(value).is_some()
}

/// Durations of `number` seconds, milliseconds and nanoseconds.
pub(super) fn samples(number: i128) -> impl Iterator<Item = Operand> {
    [SECOND, 1_000_000, 1]
        .into_iter()
        .filter_map(move |unit| held(number.checked_mul(unit)?))
}

fn after_the_type(path: &str) -> Option<&str> {
    path.trim_start_matches("std::")
        .trim_start_matches("core::")
        .trim_start_matches("time::")
        .strip_prefix("Duration::")
}

/// `Duration::ZERO`.
pub(super) fn constant(path: &str) -> Option<Operand> {
    (after_the_type(path)? == "ZERO").then(|| held(0))?
}

/// `Duration::from_millis(5)` and `Duration::new(1, 0)`.
pub(super) fn built(path: &str, arguments: &[Operand]) -> Option<Operand> {
    let name = after_the_type(path)?;
    let numbers = arguments
        .iter()
        .map(|argument| match argument {
            Operand::Int { value, .. } => Some(*value),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    match (name, numbers.as_slice()) {
        ("from_secs", [value]) => held(value.checked_mul(SECOND)?),
        ("from_millis", [value]) => held(value.checked_mul(1_000_000)?),
        ("from_micros", [value]) => held(value.checked_mul(1_000)?),
        ("from_nanos", [value]) => held(*value),
        ("new", [seconds, rest]) => held(seconds.checked_mul(SECOND)?.checked_add(*rest)?),
        _ => None,
    }
}

pub(super) fn method(name: &str, receiver: &Operand, arguments: &[Operand]) -> Option<Operand> {
    let of = nanoseconds(receiver)?;
    let number = |value: i128, ty| integer(value, Some(ty));
    let maybe = |value: Option<Operand>| Some(Operand::Maybe(value.map(Box::new)));
    match (name, arguments) {
        ("as_secs", []) => number(of / SECOND, "u64"),
        ("as_millis", []) => number(of / 1_000_000, "u128"),
        ("as_micros", []) => number(of / 1_000, "u128"),
        ("as_nanos", []) => number(of, "u128"),
        ("subsec_nanos", []) => number(of % SECOND, "u32"),
        ("subsec_micros", []) => number(of % SECOND / 1_000, "u32"),
        ("subsec_millis", []) => number(of % SECOND / 1_000_000, "u32"),
        ("is_zero", []) => Some(Operand::Bool(of == 0)),
        ("clone", []) => Some(receiver.clone()),
        ("saturating_sub", [other]) => held((of - nanoseconds(other)?).max(0)),
        ("abs_diff", [other]) => held((of - nanoseconds(other)?).abs()),
        ("checked_sub", [other]) => maybe(held(of - nanoseconds(other)?)),
        ("checked_add", [other]) => maybe(held(of.checked_add(nanoseconds(other)?)?)),
        ("min", [other]) => held(of.min(nanoseconds(other)?)),
        ("max", [other]) => held(of.max(nanoseconds(other)?)),
        ("cmp", [other]) => Some(super::std_values::ordered(of.cmp(&nanoseconds(other)?))),
        _ => None,
    }
}

/// `left op right` when either is a duration. The outer `None` when neither is.
pub(super) fn binary(op: BinaryOp, left: &Operand, right: &Operand) -> Option<Option<Operand>> {
    let factor = |value: &Operand| match value {
        Operand::Int { value, .. } if u32::try_from(*value).is_ok() => Some(*value),
        _ => None,
    };
    let (one, other) = (nanoseconds(left), nanoseconds(right));
    if one.is_none() && other.is_none() {
        return None;
    }
    let value = || match (op, one, other) {
        (BinaryOp::ArithOp(ArithOp::Add), Some(left), Some(right)) => {
            held(left.checked_add(right)?)
        }
        (BinaryOp::ArithOp(ArithOp::Sub), Some(left), Some(right)) => held(left - right),
        (BinaryOp::ArithOp(ArithOp::Mul), Some(left), None) => {
            held(left.checked_mul(factor(right)?)?)
        }
        (BinaryOp::ArithOp(ArithOp::Mul), None, Some(right)) => {
            held(right.checked_mul(factor(left)?)?)
        }
        (BinaryOp::ArithOp(ArithOp::Div), Some(left), None) => {
            held(left.checked_div(factor(right)?)?)
        }
        (BinaryOp::CmpOp(op @ (CmpOp::Eq { .. } | CmpOp::Ord { .. })), Some(left), Some(right)) => {
            Some(Operand::Bool(super::compare(op, &left, &right)))
        }
        _ => None,
    };
    Some(value())
}
