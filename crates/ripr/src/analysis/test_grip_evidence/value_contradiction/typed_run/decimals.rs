//! Decimal numbers (#21656).
//!
//! A run computes them as the compiled code does: every operation here gives
//! the one result that IEEE 754 allows. The last digit of `sin`, `powf`, `powi`
//! and the like depends on the platform (#21788). A test passes with the value it
//! gets here or gives no answer, and two results that far apart count as one.

use super::reader::Type;
use super::values::{self, Data, IntType, Unlinked};
use ra_ap_syntax::ast::{self, ArithOp};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FloatType {
    /// `f32`. Its values are held as the `f64` of the same value.
    Single,
    /// `f64`.
    Double,
}

/// A value, and its type where one is known.
type Decimal = (f64, Option<FloatType>);

impl FloatType {
    pub(super) fn named(name: &str) -> Option<Self> {
        match name {
            "f32" => Some(FloatType::Single),
            "f64" => Some(FloatType::Double),
            _ => None,
        }
    }

    fn round(self, value: f64) -> f64 {
        match self {
            FloatType::Single => f64::from(value as f32),
            FloatType::Double => value,
        }
    }

    /// How far apart two results may be, for their size, to be the same but for
    /// rounding.
    fn tolerance(self) -> f64 {
        match self {
            FloatType::Single => 1e-4,
            FloatType::Double => 1e-9,
        }
    }
}

pub(super) fn literal(value: f64, ty: Option<FloatType>) -> Data {
    Data::Float(ty.map_or(value, |ty| ty.round(value)), ty)
}

/// `value`, which is a `known`, as a value of `ty`; none for another type, or
/// for a literal that lies in the middle between two `f32`: it was rounded to
/// an `f64` here, so which of them it spells is lost.
pub(super) fn held(value: f64, known: Option<FloatType>, ty: Option<FloatType>) -> Option<Data> {
    let single = value as f32;
    let back = f64::from(single);
    // The other neighbour of a value that lies between two; none for an `f32`.
    let other = match back.partial_cmp(&value) {
        Some(Ordering::Less) => Some(f64::from(single.next_up())),
        Some(Ordering::Greater) => Some(f64::from(single.next_down())),
        _ => None,
    };
    let between = other.is_some_and(|other| {
        let distance = (value - back).abs().partial_cmp(&(other - value).abs());
        distance == Some(Ordering::Equal)
    });
    let lost = known.is_none() && ty == Some(FloatType::Single) && between;
    (!lost && (known.is_none() || known == ty)).then(|| literal(value, ty))
}

/// The value that a literal such as `1_000.5f64` spells.
pub(super) fn spelled(number: &ast::FloatNumber) -> Option<f64> {
    number.value_string().parse().ok()
}

/// `f64::MAX` and `std::f64::consts::PI`.
pub(super) fn constant(qualifier: &str, name: &str) -> Option<Data> {
    let (ty, of_the_type) = match qualifier {
        "std::f64::consts" | "core::f64::consts" => (FloatType::Double, false),
        "std::f32::consts" | "core::f32::consts" => (FloatType::Single, false),
        name => (FloatType::named(name)?, true),
    };
    let single = ty == FloatType::Single;
    let value = match name {
        "PI" if !of_the_type => std::f64::consts::PI,
        "TAU" if !of_the_type => std::f64::consts::TAU,
        "E" if !of_the_type => std::f64::consts::E,
        "FRAC_PI_2" if !of_the_type => std::f64::consts::FRAC_PI_2,
        "SQRT_2" if !of_the_type => std::f64::consts::SQRT_2,
        "LN_2" if !of_the_type => std::f64::consts::LN_2,
        _ if !of_the_type => return None,
        "MAX" if single => f64::from(f32::MAX),
        "MIN" if single => f64::from(f32::MIN),
        "EPSILON" if single => f64::from(f32::EPSILON),
        "MAX" => f64::MAX,
        "MIN" => f64::MIN,
        "EPSILON" => f64::EPSILON,
        "INFINITY" => f64::INFINITY,
        "NEG_INFINITY" => f64::NEG_INFINITY,
        "NAN" => f64::NAN,
        _ => return None,
    };
    Some(literal(value, Some(ty)))
}

/// Both values in the type the operands have. `None` for two types.
fn shared(left: Decimal, right: Decimal) -> Option<(f64, f64, Option<FloatType>)> {
    let ty = match (left.1, right.1) {
        (Some(left), Some(right)) if left != right => return None,
        (left, right) => left.or(right),
    };
    let round = |(value, known)| match held(value, known, known.or(ty))? {
        Data::Float(value, _) => Some(value),
        _ => None,
    };
    Some((round(left)?, round(right)?, ty))
}

/// `left == right`, or whether both are the same but for rounding: an
/// expression that is only put in another order may differ in the last digit.
pub(super) fn compared(left: Decimal, right: Decimal, by_operator: bool) -> Option<bool> {
    let (left, right, ty) = shared(left, right)?;
    let equal = left.partial_cmp(&right) == Some(Ordering::Equal);
    if by_operator || equal {
        return Some(equal);
    }
    if !left.is_finite() || !right.is_finite() {
        return Some(left.is_nan() && right.is_nan());
    }
    let tolerance = ty.unwrap_or(FloatType::Double).tolerance();
    Some((left - right).abs() <= tolerance * left.abs().max(right.abs()))
}

/// `Some(None)` when one of them is no number.
pub(super) fn ordering(left: Decimal, right: Decimal) -> Option<Option<Ordering>> {
    let (left, right, _) = shared(left, right)?;
    Some(left.partial_cmp(&right))
}

pub(super) fn arithmetic(
    op: ArithOp,
    left: Decimal,
    right: Decimal,
    unlinked: Unlinked,
) -> Option<Data> {
    let (left, right, ty) = shared(left, right)?;
    // Two literals round as the type they get, which is not known here.
    if ty.is_none() && !unlinked.only_doubles {
        return None;
    }
    // One operation on two `f32` rounds alike when it is done in `f64` first.
    let value = match op {
        ArithOp::Add => left + right,
        ArithOp::Sub => left - right,
        ArithOp::Mul => left * right,
        ArithOp::Div => left / right,
        ArithOp::Rem => left % right,
        _ => return None,
    };
    Some(literal(value, ty))
}

/// `value as ty`.
pub(super) fn cast(value: &Data, ty: &Type) -> Option<Data> {
    Some(match (value, ty) {
        (Data::Float(value, _), Type::Int(ty)) => {
            // What does not fit becomes the nearest limit, and no number 0.
            let whole = *value as i128;
            let held = whole.clamp(ty.low, ty.high);
            if held != whole && ty.pointer_sized() {
                return None;
            }
            Data::Int(held, Some(*ty))
        }
        (Data::Float(value, _), Type::Float(ty)) => literal(*value, Some(*ty)),
        (Data::Int(value, _), Type::Float(FloatType::Single)) => {
            literal(f64::from(*value as f32), Some(FloatType::Single))
        }
        (Data::Int(value, _), Type::Float(FloatType::Double)) => {
            literal(*value as f64, Some(FloatType::Double))
        }
        (Data::Char(character), Type::Int(ty)) => {
            Data::Int(ty.cast(i128::from(u32::from(*character)))?, Some(*ty))
        }
        (Data::Int(value, ty), Type::Char) if ty.is_none_or(IntType::is_byte) => {
            Data::Char(char::from(u8::try_from(*value).ok()?))
        }
        (value, Type::Int(ty)) => values::cast(value, *ty)?,
        _ => return None,
    })
}

/// `ty::from(value)`: the conversions that keep every value.
pub(super) fn convert(value: &Data, ty: &Type) -> Option<Data> {
    match (value, ty) {
        (Data::Float(_, Some(FloatType::Double)), Type::Float(FloatType::Single))
        | (Data::Float(..), Type::Int(_)) => None,
        // A literal takes the type that its value is converted from.
        (Data::Float(_, None), _) => None,
        (Data::Int(_, None), Type::Float(_)) => None,
        (Data::Int(_, Some(from)), Type::Float(to)) => {
            let bits = if *to == FloatType::Single { 16 } else { 32 };
            (!from.pointer_sized() && from.bits() <= bits).then(|| cast(value, ty))?
        }
        (Data::Char(_), Type::Int(to)) => (to.bits() >= 32 && !to.signed())
            .then(|| cast(value, ty))
            .flatten(),
        (value, Type::Int(ty)) => values::convert(value, *ty),
        (Data::Float(..), Type::Float(_)) | (Data::Int(_, Some(_)), Type::Char) => cast(value, ty),
        _ => None,
    }
}

pub(super) fn method(name: &str, value: f64, ty: FloatType, arguments: &[Data]) -> Option<Data> {
    if let ("powi", [Data::Int(power, _)]) = (name, arguments) {
        let power = i32::try_from(*power).ok()?;
        let value = match ty {
            FloatType::Single => f64::from((value as f32).powi(power)),
            FloatType::Double => value.powi(power),
        };
        return Some(literal(value, Some(ty)));
    }
    let result = |value: f64| Some(literal(value, Some(ty)));
    let mut others = Vec::new();
    for argument in arguments {
        match argument {
            Data::Float(other, known) if known.is_none_or(|known| known == ty) => {
                others.push(ty.round(*other));
            }
            _ => return None,
        }
    }
    match (name, others.as_slice()) {
        ("floor", []) => result(value.floor()),
        ("ceil", []) => result(value.ceil()),
        ("round", []) => result(value.round()),
        ("trunc", []) => result(value.trunc()),
        ("fract", []) => result(value.fract()),
        ("abs", []) => result(value.abs()),
        ("sqrt", []) => result(value.sqrt()),
        ("recip", []) => result(value.recip()),
        ("signum", []) => result(value.signum()),
        ("min", [other]) => result(value.min(*other)),
        ("max", [other]) => result(value.max(*other)),
        // Any other pair of limits panics.
        ("clamp", [low, high]) if low <= high => result(value.clamp(*low, *high)),
        ("is_nan", []) => Some(Data::Bool(value.is_nan())),
        ("is_finite", []) => Some(Data::Bool(value.is_finite())),
        ("is_infinite", []) => Some(Data::Bool(value.is_infinite())),
        ("is_sign_negative", []) if !value.is_nan() => Some(Data::Bool(value.is_sign_negative())),
        ("is_sign_positive", []) if !value.is_nan() => Some(Data::Bool(value.is_sign_positive())),
        ("to_string", []) => Some(Data::Text(match ty {
            FloatType::Single => (value as f32).to_string(),
            FloatType::Double => value.to_string(),
        })),
        ("round_ties_even", []) => result(value.round_ties_even()),
        ("copysign", [other]) => result(value.copysign(*other)),
        ("rem_euclid", [other]) => result(value.rem_euclid(*other)),
        ("total_cmp", [other]) => Some(values::ordering(value.total_cmp(other))),
        (_, others) => {
            let found = match ty {
                FloatType::Single => {
                    let others: Vec<f32> = others.iter().map(|other| *other as f32).collect();
                    f64::from(single(name, value as f32, &others)?)
                }
                FloatType::Double => double(name, value, others)?,
            };
            result(found)
        }
    }
}

/// The functions that are computed in the type itself.
macro_rules! functions {
    ($name:ident, $ty:ty) => {
        fn $name(name: &str, value: $ty, others: &[$ty]) -> Option<$ty> {
            Some(match (name, others) {
                ("sin", []) => value.sin(),
                ("cos", []) => value.cos(),
                ("tan", []) => value.tan(),
                ("asin", []) => value.asin(),
                ("acos", []) => value.acos(),
                ("atan", []) => value.atan(),
                ("sinh", []) => value.sinh(),
                ("cosh", []) => value.cosh(),
                ("tanh", []) => value.tanh(),
                ("exp", []) => value.exp(),
                ("exp2", []) => value.exp2(),
                ("exp_m1", []) => value.exp_m1(),
                ("ln", []) => value.ln(),
                ("ln_1p", []) => value.ln_1p(),
                ("log2", []) => value.log2(),
                ("log10", []) => value.log10(),
                ("cbrt", []) => value.cbrt(),
                ("to_radians", []) => value.to_radians(),
                ("to_degrees", []) => value.to_degrees(),
                ("powf", [other]) => value.powf(*other),
                ("log", [other]) => value.log(*other),
                ("hypot", [other]) => value.hypot(*other),
                ("atan2", [other]) => value.atan2(*other),
                ("mul_add", [factor, added]) => value.mul_add(*factor, *added),
                _ => return None,
            })
        }
    };
}

functions!(single, f32);
functions!(double, f64);
