//! The methods of an integer that look at its bits, its sign or a rounded
//! quotient (#21662).

use super::values::{Data, IntType};

/// `ty::try_from(value)`. Every refusal is the same value.
pub(super) fn fitted(value: &Data, ty: IntType) -> Option<Data> {
    // The type of a literal, which decides what converts, is not known.
    let Data::Int(value, Some(_)) = value else {
        return None;
    };
    let fits = ty.holds(*value);
    // The target decides on a number past 32 bits.
    if !fits && ty.pointer_sized() && (ty.signed() || *value >= 0) {
        return None;
    }
    let (variant, held) = if fits {
        ("Ok", Data::Int(*value, Some(ty)))
    } else {
        ("Err", Data::Refusal("out of range".to_string()))
    };
    Some(Data::Variant(variant, Some(Box::new(held))))
}

pub(super) fn method(name: &str, value: i128, ty: IntType, arguments: &[Data]) -> Option<Data> {
    let own = |value: i128| ty.holds(value).then_some(Data::Int(value, Some(ty)));
    match arguments {
        [] => match name {
            "is_positive" if ty.signed() => Some(Data::Bool(value > 0)),
            "is_negative" if ty.signed() => Some(Data::Bool(value < 0)),
            "unsigned_abs" if ty.signed() => {
                let unsigned = IntType::named(&ty.spelling().replacen('i', "u", 1))?;
                Some(Data::Int(value.abs(), Some(unsigned)))
            }
            "signum" if ty.signed() => own(value.signum()),
            "is_power_of_two" if !ty.signed() => Some(Data::Bool(value.count_ones() == 1)),
            // The root of a value below zero panics.
            "isqrt" if value >= 0 => own(value.isqrt()),
            // Zero has no logarithm.
            "ilog2" | "ilog10" if value > 0 => {
                let base = if name == "ilog2" { 2 } else { 10 };
                Some(Data::Int(value.ilog(base).into(), IntType::named("u32")))
            }
            "next_power_of_two" if value >= 0 && !ty.signed() => {
                let power = u128::try_from(value).ok()?.next_power_of_two();
                own(i128::try_from(power).ok()?)
            }
            _ => bits(name, value, ty),
        },
        [Data::Int(count, _)] if matches!(name, "rotate_left" | "rotate_right") => {
            if ty.pointer_sized() {
                return None;
            }
            let bits = i128::from(ty.bits());
            let count = count.rem_euclid(bits);
            let left = if name == "rotate_left" {
                count
            } else {
                bits - count
            };
            let held = value.rem_euclid(1 << ty.bits());
            let turned = (held << left) | (held >> (bits - left));
            own(ty.cast(turned)?)
        }
        [Data::Int(other, known)] if known.is_none_or(|known| known == ty) && ty.holds(*other) => {
            // By zero, and the least signed value by -1, both panic.
            let quotient = value.checked_div(*other).filter(|found| ty.holds(*found));
            match name {
                "rem_euclid" => own(quotient.and(value.checked_rem_euclid(*other))?),
                "div_euclid" => own(quotient.and(value.checked_div_euclid(*other))?),
                "div_ceil" if !ty.signed() => {
                    let rest = value.checked_rem(*other)?;
                    own(quotient? + i128::from(rest > 0))
                }
                "next_multiple_of" if !ty.signed() => {
                    let rest = value.checked_rem(*other)?;
                    own(value + (other - rest) % other)
                }
                "overflowing_add" | "overflowing_sub" | "overflowing_mul"
                    if !ty.pointer_sized() =>
                {
                    let found = match name {
                        "overflowing_add" => value + other,
                        "overflowing_sub" => value - other,
                        _ => value.checked_mul(*other)?,
                    };
                    let past = Data::Bool(!ty.holds(found));
                    Some(Data::Tuple(vec![own(ty.cast(found)?)?, past]))
                }
                "abs_diff" if !ty.signed() => own((value - other).abs()),
                _ => None,
            }
        }
        _ => None,
    }
}

fn bits(name: &str, value: i128, ty: IntType) -> Option<Data> {
    // How many bits there are depends on the target.
    if ty.pointer_sized() && (name != "count_ones" || value < 0) {
        return None;
    }
    let all = 1i128 << ty.bits();
    let held = value.rem_euclid(all);
    if name == "swap_bytes" || name == "reverse_bits" {
        // The bits of the type stand at the end that the 128 turn from.
        let whole = u128::try_from(held).ok()? << (i128::BITS - ty.bits());
        let turned = if name == "swap_bytes" {
            whole.swap_bytes()
        } else {
            whole.reverse_bits()
        };
        return Some(Data::Int(ty.cast(i128::try_from(turned).ok()?)?, Some(ty)));
    }
    let found = match name {
        "count_ones" => held.count_ones(),
        "count_zeros" => ty.bits() - held.count_ones(),
        "leading_zeros" => held.leading_zeros() - (i128::BITS - ty.bits()),
        "trailing_zeros" => (held | all).trailing_zeros(),
        _ => return None,
    };
    Some(Data::Int(i128::from(found), IntType::named("u32")))
}
