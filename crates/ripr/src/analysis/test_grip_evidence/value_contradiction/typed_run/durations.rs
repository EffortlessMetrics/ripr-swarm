//! `std::time::Duration` (#21662), computed by the standard library itself.

use super::values::{Data, IntType, optional};
use ra_ap_syntax::ast::ArithOp;
use std::time::Duration;

/// The functions that make a duration of one number.
pub(super) const UNITS: [&str; 4] = ["from_secs", "from_millis", "from_micros", "from_nanos"];

pub(super) fn from_units(unit: &str, amount: &Data) -> Option<Data> {
    let Data::Int(amount, _) = amount else {
        return None;
    };
    let amount = u64::try_from(*amount).ok()?;
    Some(Data::Duration(match unit {
        "from_secs" => Duration::from_secs(amount),
        "from_millis" => Duration::from_millis(amount),
        "from_micros" => Duration::from_micros(amount),
        "from_nanos" => Duration::from_nanos(amount),
        _ => return None,
    }))
}

/// `None` where the operator panics.
pub(super) fn arithmetic(op: ArithOp, left: Duration, right: &Data) -> Option<Data> {
    let found = match (op, right) {
        (ArithOp::Add, Data::Duration(right)) => left.checked_add(*right),
        (ArithOp::Sub, Data::Duration(right)) => left.checked_sub(*right),
        (ArithOp::Mul, Data::Int(right, _)) => left.checked_mul(u32::try_from(*right).ok()?),
        (ArithOp::Div, Data::Int(right, _)) => left.checked_div(u32::try_from(*right).ok()?),
        _ => None,
    };
    found.map(Data::Duration)
}

pub(super) fn method(name: &str, value: Duration, arguments: &[Data]) -> Option<Data> {
    let number = |value: u128, ty: &str| {
        let value = i128::try_from(value).ok()?;
        Some(Data::Int(value, IntType::named(ty)))
    };
    match arguments {
        [] => match name {
            "is_zero" => Some(Data::Bool(value.is_zero())),
            "as_secs" => number(value.as_secs().into(), "u64"),
            // A `u128` is no type here, so the number has none until a cast.
            "as_millis" => number(value.as_millis(), "u128"),
            "as_micros" => number(value.as_micros(), "u128"),
            "as_nanos" => number(value.as_nanos(), "u128"),
            "subsec_millis" => number(value.subsec_millis().into(), "u32"),
            "subsec_micros" => number(value.subsec_micros().into(), "u32"),
            "subsec_nanos" => number(value.subsec_nanos().into(), "u32"),
            _ => None,
        },
        [Data::Duration(other)] => match name {
            "min" => Some(Data::Duration(value.min(*other))),
            "max" => Some(Data::Duration(value.max(*other))),
            "saturating_sub" => Some(Data::Duration(value.saturating_sub(*other))),
            "saturating_add" => Some(Data::Duration(value.saturating_add(*other))),
            "checked_sub" => Some(optional(value.checked_sub(*other).map(Data::Duration))),
            "checked_add" => Some(optional(value.checked_add(*other).map(Data::Duration))),
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn examples() -> Vec<Data> {
    let examples = [
        Duration::ZERO,
        Duration::from_secs(1),
        Duration::from_millis(1_500),
        Duration::new(90, 5),
        Duration::from_secs(7_200),
    ];
    examples.into_iter().map(Data::Duration).collect()
}
